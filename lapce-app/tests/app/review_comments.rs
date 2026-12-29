//! What is kept of a review's comments, before any view shows them.

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use floem::reactive::{Scope, SignalGet, SignalWith};
use floem_rope::Rope;
use lapce_app::{
    review::{
        all_comments::WorkComments,
        comment::{About, Comment, CommentSide, now},
        place::CommentPlace,
        places::{CommentPlaces, Wanted},
    },
    window_tab::WindowTabData,
};
use lapce_rpc::{
    buffer::BufferId,
    source_control::{PieceOfWork, WorkBefore, WorkName},
};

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
        comments.add(comment);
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

fn text_of(lapce: &Lapce, file: &'static str) -> Option<String> {
    read_first_tab(lapce, move |tab| tab.review.text_of(file))
}

pub fn the_text_of_a_file_with_a_comment_is_told_of() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    let [a, b, c] = ["a.txt", "b.txt", "folder/c.txt"];
    let folder = lapce.fixture.workspace().to_path_buf();
    std::fs::create_dir(folder.join("folder")).unwrap();
    lapce.settle();
    assert_eq!(text_of(&lapce, a), None, "nobody asks for it");
    write(&lapce, "one", "a.txt");
    // Without a change, so that it is in no list.
    write(&lapce, "two", "b.txt");
    let wait = |lapce: &mut Lapce, file: &'static str, before: Option<String>| {
        lapce.wait_until_app("another text", move |lapce| {
            let now = text_of(lapce, file);
            now.is_some() && now != before
        });
    };
    wait(&mut lapce, a, None);
    wait(&mut lapce, b, None);
    // As many lines are added and removed as before.
    let before = text_of(&lapce, a);
    std::fs::write(folder.join(a), "alpha\nagain\n").unwrap();
    wait(&mut lapce, a, before);

    std::fs::rename(folder.join(b), folder.join(c)).unwrap();
    wait(&mut lapce, c, None);
    let file = read_first_tab(&lapce, |tab| {
        let all = comments(tab).unwrap().all().get_untracked().unwrap();
        tab.review.file_of(&all[1].about[0])
    });
    assert_eq!(file.as_deref(), Some(c));

    // The last ones go, and nobody asks any more.
    read_first_tab(&lapce, |tab| {
        let comments = comments(tab).unwrap();
        for id in comments.all().inner().keys() {
            comments.change(&id, |comment| {
                comment.delete();
                comment.end_way_back();
            });
        }
    });
    lapce.wait_until_app("no text is told of", move |lapce| {
        text_of(lapce, a).is_none()
    });
}

/// An answer of the disk is of a state that can be over.
pub fn what_is_typed_while_the_disk_answers_stays() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    write(&lapce, "one", "a.txt");
    wait_for(&mut lapce, &[(1, "one")]);
    lapce.with_app(|app| {
        let window = app.windows.get_untracked().values().next().cloned();
        let (_, tab) = window.unwrap().window_tabs.get_untracked()[0].clone();
        let comments = comments(&tab).unwrap();
        let id = comments.all().inner().keys()[0].clone();
        comments.change(&id, |comment| comment.set_text("two".into()));
        // It is written, and its answer waits for this thread.
        app.comments.flush();
        comments.change(&id, |comment| comment.set_text("three".into()));
        CHANGED_TO.set(Vec::new());
        Scope::new().create_effect(move |_| {
            let text = comments.one(&id).text().get();
            CHANGED_TO.with_borrow_mut(|to| to.push(text));
        });
    });
    lapce.settle();
    write(&lapce, "last", "a.txt");
    wait_for(&mut lapce, &[(1, "three"), (2, "last")]);
    let seen = lapce.with_app(|_| CHANGED_TO.take());
    assert_eq!(seen, ["three"]);
}

/// Who shows one comment, the list or a number runs again for what it shows alone.
pub fn a_letter_runs_what_shows_its_comment() {
    const NAMES: [&str; 5] = ["text", "other text", "other", "list", "number"];
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    write(&lapce, "one", "a.txt");
    write(&lapce, "two", "a.txt");
    wait_for(&mut lapce, &[(1, "one"), (2, "two")]);
    lapce.settle();
    let ids = read_first_tab(&lapce, |tab| {
        let comments = comments(tab).unwrap();
        let ids = comments.all().inner().keys();
        let [one, two] = [&ids[0], &ids[1]].map(|id| comments.one(id));
        let whole = two.clone();
        let list = comments.all().inner();
        let count = move || {
            let keys = list.keys().into_iter();
            let is_there = |id| !list.by_key(id).is_deleted().get();
            keys.filter(|id| is_there(id.clone())).count()
        };
        let shows: [Box<dyn Fn()>; 5] = [
            Box::new(move || drop(one.text().get())),
            Box::new(move || drop(two.text().get())),
            Box::new(move || drop(whole.get())),
            Box::new(move || drop(list.keys())),
            Box::new(move || {
                count();
            }),
        ];
        for (name, show) in NAMES.into_iter().zip(shows) {
            Scope::new().create_effect(move |_| {
                show();
                CHANGED_TO.with_borrow_mut(|to| to.push(name.to_string()));
            });
        }
        CHANGED_TO.set(Vec::new());
        ids
    });
    let ran = |lapce: &mut Lapce, change: fn(&WorkComments, &str)| {
        let id = ids[0].clone();
        read_first_tab(lapce, move |tab| change(&comments(tab).unwrap(), &id));
        let at_once = lapce.with_app(|_| CHANGED_TO.take());
        lapce.with_app(|app| app.comments.flush());
        lapce.settle();
        let by_the_disk = lapce.with_app(|_| CHANGED_TO.take());
        assert_eq!(by_the_disk, [""; 0], "the disk tells nothing new");
        at_once
    };
    let set = |comments: &WorkComments, id: &str| {
        comments.change(id, |comment| comment.set_text("ones".into()));
    };
    assert_eq!(ran(&mut lapce, set), ["text"]);
    assert_eq!(ran(&mut lapce, set), [""; 0], "it is that already");
    let delete = |comments: &WorkComments, id: &str| {
        comments.change(id, Comment::delete);
    };
    assert_eq!(ran(&mut lapce, delete), ["number"]);
}

/// Its times are told by its own clock.
pub fn a_machine_whose_clock_is_behind_has_its_comments_go_along() {
    const BEHIND: i64 = 3600;
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    write(&lapce, "why?", "a.txt");
    let branch = |name: &str| WorkName::Branch(format!("refs/heads/{name}"));
    let [main, there] = ["main", "there"].map(branch);
    lapce.with_app(move |app| {
        let window = app.windows.get_untracked().values().next().cloned();
        let (_, tab) = window.unwrap().window_tabs.get_untracked()[0].clone();
        let clock = now() / 1000 + 1 - BEHIND;
        let work = PieceOfWork {
            name: there,
            before: vec![WorkBefore {
                name: main,
                until: clock,
                is_of_base: false,
            }],
            ..tab.review.work().flatten().unwrap()
        };
        tab.review.receive_work(&Some(work), clock);
    });
    wait_for_work(&mut lapce, "refs/heads/there");
    wait_for(&mut lapce, &[(1, "why?")]);
}

pub fn windows_on_one_piece_of_work_have_one_state() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    let is_one = lapce.with_app(|app| {
        let window = app.windows.get_untracked().values().next().cloned();
        let (_, tab) = window.unwrap().window_tabs.get_untracked()[0].clone();
        let work = tab.review.work().flatten().unwrap();
        let id = |work: WorkComments| SignalGet::id(&work.all());
        let ours = id(tab.review.comments().unwrap());
        let other = app.comments.open("Local".to_string(), &work, 0);
        let remote = app.comments.open("ssh://there".to_string(), &work, 0);
        (id(other) == ours, id(remote) == ours)
    });
    assert_eq!(is_one, (true, false));
}

thread_local! {
    static CHANGED_TO: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static PLACES: RefCell<Option<CommentPlaces>> = const { RefCell::new(None) };
}

/// Each is written on another text of a long file.
pub fn many_comments_are_found_beside_the_drawing_and_none_for_a_text_before() {
    const LINES: usize = 10_000;
    let text = |changed: usize| -> String {
        (0..LINES)
            .map(|n| match n % 50 == changed % 50 {
                true => format!("{n} changed {changed}\n"),
                false => format!("{n} words\n"),
            })
            .collect()
    };
    let mut lapce = start(repository());
    let wanted: Vec<_> = (0..20)
        .map(|n| Wanted {
            comment: n.to_string(),
            about: 0,
            lines: 5_025..5_026,
            text_id: n.to_string(),
            text: text(n).into(),
        })
        .collect();
    let texts: Vec<_> = (0..5)
        .map(|n| Rope::from("above\n".repeat(n) + &text(40)))
        .collect();
    let took = lapce.with_app(move |_| {
        let places = CommentPlaces::new(Scope::new());
        let stamp = (BufferId::next(), 0);
        // Its answer is there and waits for this thread as others are asked for.
        places.look(Rope::from("other\n"), stamp, wanted[..1].to_vec());
        std::thread::sleep(Duration::from_secs(1));
        let begun = Instant::now();
        for text in texts {
            places.look(text, stamp, wanted.clone());
        }
        let took = begun.elapsed();
        PLACES.set(Some(places));
        took
    });
    let found = |lapce: &Lapce| {
        lapce.with_app(|_| {
            PLACES.with_borrow(|places| {
                places.as_ref().unwrap().found().get_untracked()
            })
        })
    };
    lapce.wait_until_app("an answer", |lapce| found(lapce).is_some());
    let (_, first) = found(&lapce).unwrap();
    assert_eq!(first.len(), 20);
    for place in first.values() {
        // Four lines above, as in the text that was last.
        let lines = 5_029..5_030;
        assert_eq!(*place, CommentPlace { lines, sign: None });
    }
    assert!(took < Duration::from_millis(500), "{took:?} to ask alone");
}

/// The logs of git can be read a moment before they are whole.
pub fn work_that_is_told_again_with_what_it_came_from_gets_its_comments() {
    let mut lapce = start(repository());
    turn_on(&mut lapce);
    wait_for_work(&mut lapce, "refs/heads/main");
    write(&lapce, "why?", "a.txt");
    let tell = |lapce: &Lapce, knows: bool| {
        lapce.with_app(move |app| {
            let window = app.windows.get_untracked().values().next().cloned();
            let (_, tab) = window.unwrap().window_tabs.get_untracked()[0].clone();
            let of = |name: &str| WorkName::Branch(format!("refs/heads/{name}"));
            let main = WorkBefore {
                name: of("main"),
                until: now() / 1000 + 1,
                is_of_base: true,
            };
            let work = PieceOfWork {
                name: of("there"),
                before: if knows { vec![main] } else { Vec::new() },
                ..tab.review.work().flatten().unwrap()
            };
            tab.review.receive_work(&Some(work), now() / 1000);
        })
    };
    tell(&lapce, false);
    wait_for_work(&mut lapce, "refs/heads/there");
    assert_eq!(told(&lapce), []);
    tell(&lapce, true);
    wait_for(&mut lapce, &[(1, "why?")]);
}
