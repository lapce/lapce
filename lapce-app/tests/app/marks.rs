//! What is reviewed of the files of Review, before any view shows it.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};

use floem::reactive::{Effect, SignalGet, SignalWith};
use floem_rope::Rope;
use lapce_app::{
    db::LapceDb,
    keypress::KeyPressFocus,
    review::{
        all_marks::{Act, AllMarks, MarkChange, WayBack},
        mark::{Judged, Lines, NEW, OLD, Reviewed, Shown, ShownText},
        reviewed::{MarkedLines, ReviewedFiles, Whole},
    },
    window_tab::WindowTabData,
};
use lapce_core::buffer::rope_text::RopeText;
use lapce_rpc::source_control::text_id;

use crate::{
    driver::{Fixture, Lapce},
    review_files::{files, go_to, path_of, text, turn_off, wait_for_kind},
    review_on::{active, start, turn_on},
    tests::{git_in, read_first_tab, restart, with_first_tab},
};

const NONE: Option<Reviewed> = Some(Reviewed::None);
const PART: Option<Reviewed> = Some(Reviewed::Part);
const ALL: Option<Reviewed> = Some(Reviewed::All);

/// What a view of the marks would have.
#[derive(Default)]
struct Seen {
    files: Option<ReviewedFiles>,
    lines: Option<MarkedLines>,
    way_back: Option<WayBack>,
    others: Vec<String>,
}

thread_local! {
    static SHOWN: RefCell<Seen> = RefCell::default();
}

/// Turns Review on if it is off, and shows how far its files are reviewed.
fn show(lapce: &mut Lapce) {
    if !crate::review_on::is_on(lapce) {
        turn_on(lapce);
    }
    crate::review_files::wait_for_the_answer(lapce);
    lapce.wait_until_app("the marks", |lapce| {
        read_first_tab(lapce, |tab| {
            Effect::untrack(|| {
                let marks = tab.review.marks();
                marks.is_some_and(|marks| marks.all().with(Option::is_some))
            })
        })
    });
    read_first_tab(lapce, |tab| {
        let files = ReviewedFiles::new(tab.scope, tab.review.clone());
        SHOWN.set(Seen {
            files: Some(files),
            ..Default::default()
        });
    });
}

fn with_files<T: Send + 'static>(
    lapce: &Lapce,
    read: impl FnOnce(&WindowTabData, &ReviewedFiles) -> T + Send + 'static,
) -> T {
    read_first_tab(lapce, |tab| {
        let files = SHOWN.with_borrow(|shown| shown.files.clone()).unwrap();
        Effect::untrack(|| read(tab, &files))
    })
}

fn reviewed(lapce: &Lapce, names: &'static [&'static str]) -> Vec<Option<Reviewed>> {
    with_files(lapce, |_, files| {
        names.iter().map(|name| files.reviewed(name)).collect()
    })
}

fn wait_for(lapce: &mut Lapce, wanted: &'static [(&'static str, Option<Reviewed>)]) {
    lapce.wait_until_app(&format!("{wanted:?}"), move |lapce| {
        with_files(lapce, move |_, files| {
            let mut wanted = wanted.iter();
            wanted.all(|(name, reviewed)| files.reviewed(name) == *reviewed)
        })
    });
}

fn act(lapce: &mut Lapce, names: &[&str], what: Whole) {
    let names: Vec<_> = names.iter().map(|name| name.to_string()).collect();
    with_files(lapce, move |_, files| {
        SHOWN.with_borrow_mut(|shown| shown.way_back = None);
        files.act_on_files(&names, what, |came| {
            SHOWN.with_borrow_mut(|shown| {
                shown.way_back = Some(came.way_back);
                shown.others = came.others;
            });
        });
    });
    wait_for_it(lapce);
}

fn wait_for_it(lapce: &mut Lapce) {
    lapce.wait_until_app("it is done", |lapce| {
        lapce.with_app(|_| SHOWN.with_borrow(|shown| shown.way_back.is_some()))
    });
}

fn others(lapce: &Lapce) -> Vec<String> {
    lapce.with_app(|_| SHOWN.with_borrow(|shown| shown.others.clone()))
}

fn write_in(lapce: &Lapce, name: &str, change: impl FnOnce(String) -> String) {
    let path = path_of(lapce, name);
    let old = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, change(old)).unwrap();
}

/// Waits till the list has been told of the text that a file has.
fn wait_for_the_list(lapce: &mut Lapce, name: &str) {
    let path = path_of(lapce, name);
    let id = text_id(&std::fs::read(&path).unwrap());
    lapce.wait_until_app("the list is told", move |lapce| {
        let (path, id) = (path.clone(), id.clone());
        read_first_tab(lapce, move |tab| told_id(tab, &path) == Some(id))
    });
}

fn told_id(tab: &WindowTabData, path: &PathBuf) -> Option<String> {
    let review = Effect::untrack(|| tab.review.review())?.ok()?;
    let file = review.files.iter().find(|file| file.diff.path() == path)?;
    file.texts.clone()?[1].clone()
}

pub fn a_marked_file_is_so_after_a_restart_and_with_the_next_work_of_an_agent() {
    let mut lapce = start(files(&["a.txt", "b.txt", "c.txt"], &[]));
    show(&mut lapce);
    let names = &["a.txt", "b.txt", "c.txt"];
    assert_eq!(reviewed(&lapce, names), [NONE, NONE, NONE]);
    act(&mut lapce, &["a.txt", "b.txt"], Whole::Mark);
    assert_eq!(reviewed(&lapce, names), [ALL, ALL, NONE]);
    let mut lapce = restart(lapce);
    show(&mut lapce);
    wait_for(
        &mut lapce,
        &[("a.txt", ALL), ("b.txt", ALL), ("c.txt", NONE)],
    );

    write_in(&lapce, "a.txt", |old| old.replace("a.txt new 150\n", "x\n"));
    wait_for(&mut lapce, &[("a.txt", PART), ("b.txt", ALL)]);
    // Lines that are not changed ones say nothing.
    write_in(&lapce, "b.txt", |old| format!("above\n{old}"));
    wait_for(&mut lapce, &[("b.txt", PART)]);
    act(&mut lapce, &["b.txt"], Whole::Mark);
    wait_for(&mut lapce, &[("a.txt", PART), ("b.txt", ALL)]);
    act(&mut lapce, &["a.txt", "b.txt"], Whole::TakeOff);
    wait_for(&mut lapce, &[("a.txt", NONE), ("b.txt", NONE)]);
    // It has none on the disk either.
    let mut lapce = restart(lapce);
    show(&mut lapce);
    lapce.settle();
    assert_eq!(reviewed(&lapce, names), [NONE, NONE, NONE]);
}

pub fn a_mark_that_was_made_just_before_a_quit_is_kept() {
    let mut lapce = start(files(&["a.txt"], &[]));
    show(&mut lapce);
    with_files(&lapce, |_, files| {
        let texts =
            [false, true].map(|is_new| Some(text("a.txt", is_new).as_str().into()));
        let lines = [Lines::all(), Lines::all()];
        files.act_on_lines("a.txt", texts, lines, Whole::Mark, |_| {});
    });
    let mut lapce = restart(lapce);
    show(&mut lapce);
    wait_for(&mut lapce, &[("a.txt", ALL)]);
}

pub fn a_file_that_is_another_than_the_list_was_told_is_not_marked() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    // The list hears of it only later.
    let path = path_of(&lapce, "a.txt");
    with_files(&lapce, move |_, files| {
        let old = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("above\n{old}")).unwrap();
        let names = ["a.txt", "b.txt"].map(str::to_string);
        files.act_on_files(&names, Whole::Mark, |came| {
            SHOWN.with_borrow_mut(|shown| {
                shown.way_back = Some(came.way_back);
                shown.others = came.others;
            });
        });
    });
    wait_for_it(&mut lapce);
    assert_eq!(others(&lapce), ["a.txt"]);
    wait_for(&mut lapce, &[("a.txt", NONE), ("b.txt", ALL)]);
    wait_for_the_list(&mut lapce, "a.txt");
    act(&mut lapce, &["a.txt"], Whole::Mark);
    wait_for(&mut lapce, &[("a.txt", ALL)]);
}

pub fn an_act_is_taken_back_where_its_marks_still_are() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    act(&mut lapce, &["a.txt"], Whole::Mark);
    // This one marks the other alone.
    act(&mut lapce, &["a.txt", "b.txt"], Whole::Mark);
    wait_for(&mut lapce, &[("a.txt", ALL), ("b.txt", ALL)]);
    with_files(&lapce, |_, files| {
        let way_back = SHOWN
            .with_borrow_mut(|shown| shown.way_back.take())
            .unwrap();
        files.take_back(way_back, |_| {});
    });
    wait_for(&mut lapce, &[("a.txt", ALL), ("b.txt", NONE)]);
}

pub fn an_act_is_taken_back_after_its_file_was_renamed() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    act(&mut lapce, &["a.txt"], Whole::Mark);
    let folder = lapce.fixture.workspace().to_path_buf();
    std::fs::rename(folder.join("a.txt"), folder.join("c.txt")).unwrap();
    wait_for(&mut lapce, &[("c.txt", ALL)]);
    with_files(&lapce, |_, files| {
        let way_back = SHOWN
            .with_borrow_mut(|shown| shown.way_back.take())
            .unwrap();
        files.take_back(way_back, |_| {
            SHOWN.with_borrow_mut(|shown| shown.way_back = Some(Vec::new()));
        });
    });
    wait_for_it(&mut lapce);
    lapce.settle();
    assert_eq!(reviewed(&lapce, &["c.txt"]), [NONE]);
}

pub fn a_file_that_is_deleted_while_it_is_open_can_be_marked() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    let path = path_of(&lapce, "a.txt");
    std::fs::remove_file(&path).unwrap();
    lapce.wait_until_app("the list tells that it is deleted", move |lapce| {
        let path = path.clone();
        read_first_tab(lapce, move |tab| {
            let review = Effect::untrack(|| tab.review.review());
            let review = review.and_then(Result::ok).unwrap();
            let mut files = review.files.iter();
            let file = files.find(|file| file.diff.path() == &path);
            let ids = file.and_then(|file| file.texts.clone());
            ids.is_some_and(|ids| ids[NEW].is_none())
        })
    });
    act(&mut lapce, &["a.txt"], Whole::Mark);
    lapce.settle();
    assert_eq!(others(&lapce), Vec::<String>::new());
    assert_eq!(reviewed(&lapce, &["a.txt"]), [ALL]);
}

/// Another Lapce has marked the other lines of the file, and this one has not heard of it when a
/// person marks the rest.
pub fn a_file_that_two_lapces_have_marked_by_halves_is_reviewed() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    let texts = [false, true].map(|is_new| text("a.txt", is_new));
    let theirs = texts.clone();
    with_files(&lapce, move |tab, _| {
        let all = AllMarks::new(LapceDb::global().comments_folder());
        let work = tab.review.work().flatten().unwrap();
        let machine = tab.common.workspace.kind.to_string();
        let marks = all.open(machine, &work, 0);
        let shown = Shown {
            base: tab.review.review().unwrap().unwrap().base.clone(),
            base_path: Some("a.txt".into()),
            texts: theirs
                .map(|text| Some(ShownText::from(Rope::from(text.as_str())))),
        };
        let lines = [Lines::default(), Lines::all()];
        let act = Act::Mark(shown, lines);
        let change = Cell::new(Some(MarkChange::new("a.txt".into(), None, act)));
        tab.scope.create_effect(move |_| {
            if marks.all().with(Option::is_none) {
                return;
            }
            if let Some(change) = change.take() {
                let all = all.clone();
                marks.act(vec![change], move |way_back| {
                    all.flush();
                    SHOWN.with_borrow_mut(|shown| shown.way_back = Some(way_back));
                });
            }
        });
    });
    wait_for_it(&mut lapce);
    assert_eq!(reviewed(&lapce, &["a.txt"]), [NONE], "it has heard of it");
    with_files(&lapce, move |_, files| {
        let texts = texts.map(|text| Some(text.as_str().into()));
        let lines = [Lines::all(), Lines::default()];
        files.act_on_lines("a.txt", texts, lines, Whole::Mark, |_| {});
    });
    wait_for(&mut lapce, &[("a.txt", ALL)]);
}

pub fn a_file_that_is_renamed_twice_keeps_its_marks() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    let folder = lapce.fixture.workspace().to_path_buf();
    let to = |from: &str, to: &str| {
        std::fs::rename(folder.join(from), folder.join(to)).unwrap();
    };
    act(&mut lapce, &["a.txt"], Whole::Mark);
    to("a.txt", "c.txt");
    wait_for(&mut lapce, &[("c.txt", ALL)]);
    write_in(&lapce, "c.txt", |old| format!("above\n{old}"));
    wait_for(&mut lapce, &[("c.txt", PART)]);
    act(&mut lapce, &["c.txt"], Whole::Mark);
    wait_for(&mut lapce, &[("c.txt", ALL)]);
    to("c.txt", "d.txt");
    wait_for(&mut lapce, &[("d.txt", ALL)]);
    to("d.txt", "a.txt");
    wait_for(&mut lapce, &[("a.txt", ALL)]);
    act(&mut lapce, &["a.txt"], Whole::TakeOff);
    wait_for(&mut lapce, &[("a.txt", NONE)]);
    let mut lapce = restart(lapce);
    show(&mut lapce);
    lapce.settle();
    assert_eq!(reviewed(&lapce, &["a.txt"]), [NONE]);
}

pub fn a_renamed_file_keeps_its_marks() {
    let fixture = files(&["a.txt", "b.txt"], &["same.txt"]);
    let folder = fixture.workspace().to_path_buf();
    std::fs::write(folder.join("new.txt"), text("new", false)).unwrap();
    std::fs::write(folder.join("empty.txt"), "").unwrap();
    let mut lapce = start(fixture);
    show(&mut lapce);
    act(
        &mut lapce,
        &["a.txt", "b.txt", "new.txt", "empty.txt"],
        Whole::Mark,
    );
    std::fs::create_dir(folder.join("in")).unwrap();
    let to = |from: &str, to: &str| {
        std::fs::rename(folder.join(from), folder.join(to)).unwrap();
    };
    to("a.txt", "in/a.txt");
    to("new.txt", "in/new.txt");
    to("same.txt", "in/same.txt");
    wait_for(
        &mut lapce,
        &[
            ("in/a.txt", ALL),
            ("in/new.txt", ALL),
            ("in/same.txt", NONE),
            ("empty.txt", ALL),
        ],
    );
    // One that is only renamed has no line to mark.
    act(&mut lapce, &["in/same.txt", "in/a.txt"], Whole::Mark);
    wait_for(&mut lapce, &[("in/same.txt", ALL), ("in/a.txt", ALL)]);
    let mut lapce = restart(lapce);
    show(&mut lapce);
    let all = &[
        "in/a.txt",
        "in/new.txt",
        "in/same.txt",
        "empty.txt",
        "b.txt",
    ];
    lapce.wait_until_app("all are marked", |lapce| {
        reviewed(lapce, all).iter().all(|of| *of == ALL)
    });
    // Back again, and with a line of its own.
    write_in(&lapce, "in/same.txt", |old| format!("above\n{old}"));
    to("in/a.txt", "a.txt");
    wait_for(&mut lapce, &[("a.txt", ALL), ("in/same.txt", NONE)]);
}

/// What the disk has is known by its id, and says nothing of what was typed.
pub fn an_open_file_with_an_unsaved_line_is_not_all_reviewed() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    act(&mut lapce, &["a.txt", "b.txt"], Whole::Mark);
    turn_off(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", false);
    with_first_tab(&mut lapce, |tab| active(tab).receive_char("typed "));
    show(&mut lapce);
    wait_for(&mut lapce, &[("a.txt", PART), ("b.txt", ALL)]);
    turn_off(&mut lapce);
}

pub fn an_open_file_is_judged_by_the_base_as_it_goes_on() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    act(&mut lapce, &["a.txt"], Whole::Mark);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    assert_eq!(reviewed(&lapce, &["a.txt"]), [ALL]);
    // The commit has another line than the disk, which nobody has looked at.
    let folder = lapce.fixture.workspace().to_path_buf();
    let committed = text("a.txt", false).replace("a.txt 60\n", "other\n");
    std::fs::write(folder.join(".git/committed"), committed).unwrap();
    let id = git_in(&folder, &["hash-object", "-w", ".git/committed"]);
    let entry = format!("100644,{},a.txt", id.trim());
    git_in(&folder, &["update-index", "--cacheinfo", &entry]);
    git_in(&folder, &["commit", "-q", "-m", "another line"]);
    wait_for(&mut lapce, &[("a.txt", PART), ("b.txt", NONE)]);
    turn_off(&mut lapce);
}

/// Nothing is written after the rename, so the marks still go by the name that it had.
pub fn a_file_that_was_just_renamed_can_get_more_marks_or_lose_them() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    let mark = |lapce: &Lapce, name: &'static str, old: Lines, new: Lines| {
        with_files(lapce, move |_, files| {
            let text = |is_new| Some(text("b.txt", is_new).as_str().into());
            let texts = [false, true].map(text);
            files.act_on_lines(name, texts, [old, new], Whole::Mark, |_| {});
        });
    };
    act(&mut lapce, &["a.txt"], Whole::Mark);
    mark(&lapce, "b.txt", Lines::default(), Lines::all());
    wait_for(&mut lapce, &[("a.txt", ALL), ("b.txt", PART)]);
    let folder = lapce.fixture.workspace().to_path_buf();
    for (from, to) in [("a.txt", "c.txt"), ("b.txt", "d.txt")] {
        std::fs::rename(folder.join(from), folder.join(to)).unwrap();
    }
    wait_for(&mut lapce, &[("c.txt", ALL), ("d.txt", PART)]);
    mark(&lapce, "d.txt", Lines::all(), Lines::default());
    act(&mut lapce, &["c.txt"], Whole::TakeOff);
    wait_for(&mut lapce, &[("c.txt", NONE), ("d.txt", ALL)]);
    let mut lapce = restart(lapce);
    show(&mut lapce);
    wait_for(&mut lapce, &[("c.txt", NONE), ("d.txt", ALL)]);
    lapce.settle();
    assert_eq!(reviewed(&lapce, &["c.txt"]), [NONE]);
}

pub fn a_repository_and_a_file_that_is_left_out_can_be_marked() {
    let fixture = Fixture::new()
        .file("in/kept.txt", "kept\n")
        .file("out/a.txt", "one\ntwo\n")
        .git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    git_in(&folder, &["checkout", "-q", "-b", "work"]);
    std::fs::write(folder.join("out/a.txt"), "one\nII\n").unwrap();
    git_in(&folder, &["commit", "-q", "-a", "-m", "work"]);
    git_in(&folder, &["sparse-checkout", "set", "in"]);
    assert!(!folder.join("out/a.txt").exists());
    let inner = folder.join("in/inner");
    std::fs::create_dir(&inner).unwrap();
    std::fs::write(inner.join("b.txt"), "b\n").unwrap();
    git_in(&inner, &["init", "-q"]);
    git_in(&inner, &["add", "b.txt"]);
    let commit = ["commit", "-q", "--allow-empty", "-m", "inner"];
    git_in(&inner, &commit);
    let mut lapce = start(fixture);
    show(&mut lapce);
    act(&mut lapce, &["in/inner", "out/a.txt"], Whole::Mark);
    assert_eq!(others(&lapce), Vec::<String>::new());
    wait_for(&mut lapce, &[("in/inner", ALL), ("out/a.txt", ALL)]);
    // It is another one with the next commit in it.
    git_in(&inner, &commit);
    wait_for(&mut lapce, &[("in/inner", NONE), ("out/a.txt", ALL)]);
}

pub fn marks_go_with_the_work_and_stay_over_a_commit() {
    let mut lapce = start(files(&["a.txt", "b.txt"], &[]));
    show(&mut lapce);
    act(&mut lapce, &["a.txt"], Whole::Mark);
    let folder = lapce.fixture.workspace().to_path_buf();
    git_in(&folder, &["switch", "-q", "-c", "work"]);
    lapce.wait_until_app("the branch", |lapce| {
        read_first_tab(lapce, |tab| {
            let work = Effect::untrack(|| tab.review.work()).flatten();
            work.is_some_and(|work| {
                format!("{:?}", work.name).contains("refs/heads/work")
            })
        })
    });
    wait_for(&mut lapce, &[("a.txt", ALL), ("b.txt", NONE)]);
    // The list goes on against main, from which the commit is one ahead.
    git_in(&folder, &["commit", "-q", "-a", "-m", "work"]);
    wait_for(&mut lapce, &[("a.txt", ALL), ("b.txt", NONE)]);
    lapce.settle();
    assert_eq!(reviewed(&lapce, &["a.txt", "b.txt"]), [ALL, NONE]);
}

fn follow(lapce: &Lapce, name: &'static str) {
    with_files(lapce, move |tab, files| {
        let diff = tab.main_split.active_diff().unwrap();
        let shown = move || {
            [&diff.left, &diff.right].map(|side| {
                let doc = side.doc_signal().get();
                Some(doc.buffer.with(|buffer| buffer.text().clone()))
            })
        };
        let lines = MarkedLines::new(diff.scope, files, name.into(), shown);
        SHOWN.with_borrow_mut(|shown| shown.lines = Some(lines));
    });
}

fn judged(lapce: &Lapce) -> Option<Judged> {
    lapce.with_app(|_| {
        SHOWN.with_borrow(|shown| {
            Effect::untrack(|| shown.lines.as_ref().unwrap().judged())
        })
    })
}

fn wait_for_lines(lapce: &mut Lapce, new: &'static [usize], old: &'static [usize]) {
    lapce.wait_until_app(&format!("{new:?} {old:?}"), move |lapce| {
        judged(lapce).is_some_and(|judged| {
            let of = |side: usize| judged.marked[side].iter().collect::<Vec<_>>();
            of(NEW) == new && of(OLD) == old
        })
    });
}

/// In the difference that is open, with what is typed there or written on the disk.
pub fn lines_are_marked_in_the_texts_that_were_shown() {
    let mut lapce = start(files(&["a.txt"], &[]));
    show(&mut lapce);
    go_to(&mut lapce, "a.txt", None, true);
    wait_for_kind(&mut lapce, "a.txt", true);
    follow(&lapce, "a.txt");
    let at = |word: &str| {
        let of = text("a.txt", true);
        of.lines().position(|line| line == word).unwrap()
    };
    let line = at("a.txt new 150");
    wait_for_lines(&mut lapce, &[], &[]);
    let texts = with_files(&lapce, |tab, _| {
        let diff = tab.main_split.active_diff().unwrap();
        [&diff.left, &diff.right].map(|side| {
            let doc = side.doc_signal().get();
            let text: Rope = doc.buffer.with(|buffer| buffer.text().clone());
            text.to_string()
        })
    });
    // An agent writes between the picture and the key.
    write_in(&lapce, "a.txt", |old| {
        format!("above\n{}", old.replace("a.txt new 20\n", "again\n"))
    });
    wait_for_the_list(&mut lapce, "a.txt");
    lapce.settle();
    with_files(&lapce, move |_, files| {
        let texts = texts.map(|text| Some(Rope::from(text)));
        let lines = [Lines::default(), Lines::all()];
        SHOWN.with_borrow_mut(|shown| shown.way_back = None);
        files.act_on_lines("a.txt", texts, lines, Whole::Mark, |way_back| {
            SHOWN.with_borrow_mut(|shown| shown.way_back = Some(way_back));
        });
    });
    wait_for_it(&mut lapce);
    lapce.wait_until_app("the line has its mark", move |lapce| {
        judged(lapce).is_some_and(|of| of.marked[NEW].contains(line + 1))
    });
    let of = judged(&lapce).unwrap();
    let now = std::fs::read_to_string(path_of(&lapce, "a.txt")).unwrap();
    let again = now.lines().position(|line| line == "again").unwrap();
    for written in [0, again] {
        assert!(of.changed[NEW].contains(written), "{of:?}");
        assert!(!of.marked[NEW].contains(written), "{of:?}");
    }
    assert!(of.marked[OLD].is_empty());
    wait_for(&mut lapce, &[("a.txt", PART)]);
    turn_off(&mut lapce);
}

/// The proxy and the app have one id for a text.
pub fn a_text_has_the_id_that_the_list_tells() {
    let fixture = Fixture::new()
        .file("crlf.txt", "one\r\ntwo\r\n")
        .file("bom.txt", "\u{feff}one\n")
        .file("bare.txt", "one")
        .git(
            "main",
            &[
                ("crlf.txt", "one\r\nthree\r\n"),
                ("bom.txt", "\u{feff}two\n"),
                ("bare.txt", "two"),
            ],
        );
    let mut lapce = start(fixture);
    show(&mut lapce);
    for name in ["crlf.txt", "bom.txt", "bare.txt"] {
        go_to(&mut lapce, name, None, true);
        wait_for_kind(&mut lapce, name, true);
        let path = path_of(&lapce, name);
        let [open, told] = read_first_tab(&lapce, move |tab| {
            Effect::untrack(|| {
                let docs = tab.main_split.docs.get();
                let text = docs[&path].buffer.with(|of| of.text().to_string());
                [Some(text_id(text.as_bytes())), told_id(tab, &path)]
            })
        });
        assert_eq!(open, told, "{name}");
    }
}
