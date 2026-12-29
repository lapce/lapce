//! Files of another worktree of the window's repository.

use floem::reactive::{Effect, SignalGet, SignalUpdate, SignalWith};
use lapce_app::{command::LapceWorkbenchCommand, window_tab::Focus};
use lapce_rpc::file::PathObject;

use crate::{
    comment_box::{press, texts, wait_for_the_work},
    driver::{Fixture, Lapce, has_node},
    language_server::Script,
    review_files::{files, go_to, path_of},
    review_on::{active, has_words, send, turn_on},
    tests::{
        git_in, lapce_focus, read_first_tab, restart,
        wait_till_the_server_has_a_file, with_first_tab,
    },
};

/// Has the worktree of the branch "low" in the folder "low" of the window's, with a file more.
fn with_low(fixture: Fixture) -> Fixture {
    let add = ["worktree", "add", "--quiet", "-b", "low", "low"];
    git_in(fixture.workspace(), &add);
    fixture.file("low/only-low.txt", "alpha\n")
}

fn open(lapce: &mut Lapce, name: &str, line: Option<usize>) {
    go_to(lapce, name, line, true);
    wait_for(lapce, name);
}

fn wait_for(lapce: &mut Lapce, name: &str) {
    let path = path_of(lapce, name);
    lapce.wait_until_app(name, move |lapce| {
        let path = path.clone();
        read_first_tab(lapce, move |tab| {
            let is_loaded = || active(tab).doc().loaded();
            tab.main_split.active_path() == Some(path) && is_loaded()
        })
    });
    lapce.settle();
}

fn note(lapce: &Lapce) -> Option<String> {
    read_first_tab(lapce, |tab| {
        let note = tab.common.caret_note.get_untracked();
        note.map(|note| note.why.words().into_owned())
    })
}

/// What the text in front shows, with the texts of the comments.
fn shown(lapce: &Lapce) -> Vec<String> {
    read_first_tab(lapce, |tab| {
        Effect::untrack(|| {
            let Some(comments) = active(tab).comments.get() else {
                return Vec::new();
            };
            let work = comments.work();
            let shown = comments.shown().get().into_iter();
            let shown = shown.filter(|of| !of.is_deleted);
            shown
                .map(|of| work.with_text(&of.id, str::to_string))
                .collect()
        })
    })
}

fn write(lapce: &mut Lapce, text: &str) {
    press(lapce, "c");
    lapce.type_keys(text);
    press(lapce, "Escape");
}

pub fn a_server_hears_nothing_of_a_file_in_another_worktree() {
    let script = Script::new().hover("told").definition("low/a.txt", 41);
    let fixture = with_low(files(&["a.txt"], &["b.txt"])).language_server(script);
    let mut lapce = Lapce::start(fixture);
    let heard = |lapce: &Lapce, name: &str| {
        let all = lapce.fixture.server_received().into_iter();
        let of_file = all.filter(|of| {
            let uri = of["params"]["textDocument"]["uri"].as_str();
            uri.is_some_and(|uri| uri.ends_with(name))
        });
        let methods = of_file.map(|of| {
            let method = of["method"].as_str().unwrap();
            method.rsplit('/').next().unwrap().to_string()
        });
        methods.collect::<Vec<_>>()
    };
    open(&mut lapce, "a.txt", Some(3));
    wait_till_the_server_has_a_file(&mut lapce);

    // By a definition, from the explorer and as a dialog does.
    lapce.press_key("F12", &[]);
    wait_for(&mut lapce, "low/a.txt");
    let line = read_first_tab(&lapce, |tab| {
        let editor = active(tab);
        let offset = editor.cursor().with_untracked(|cursor| cursor.offset());
        editor.editor.line_of_offset(offset)
    });
    assert_eq!(line, 41);
    let edited = |lapce: &mut Lapce, name: &str| {
        lapce.focus_editor();
        lapce.type_keys("x");
        send(lapce, LapceWorkbenchCommand::SaveAll);
        lapce.wait_until_app("it is saved", |lapce| {
            read_first_tab(lapce, |tab| {
                active(tab).doc().buffer.with_untracked(|b| b.is_pristine())
            })
        });
        let text = std::fs::read_to_string(path_of(lapce, name)).unwrap();
        assert!(text.contains('x'), "{name}: {text}");
    };
    edited(&mut lapce, "low/a.txt");
    lapce.click_node("Label value=\"low\"");
    lapce.wait_for("its files", |o| has_words(o, "only-low.txt"));
    lapce.click_node("Label value=\"only-low.txt\"");
    wait_for(&mut lapce, "low/only-low.txt");
    edited(&mut lapce, "low/only-low.txt");
    let path = path_of(&lapce, "low/b.txt");
    with_first_tab(&mut lapce, move |tab| {
        tab.open_paths(&[PathObject::from_path(path, false)]);
    });
    wait_for(&mut lapce, "low/b.txt");
    edited(&mut lapce, "low/b.txt");

    // What needs a server says so.
    for (key, what) in [("F12", "Go to definition"), ("F2", "Rename")] {
        press(&mut lapce, key);
        let words = format!("{what} needs the window tab of this work.");
        assert_eq!(note(&lapce), Some(words), "{key}");
        press(&mut lapce, "ArrowLeft");
        assert_eq!(note(&lapce), None);
    }
    send(&mut lapce, LapceWorkbenchCommand::FindReferences);
    lapce.settle();
    let words = "Find references needs the window tab of this work.";
    assert_eq!(note(&lapce).as_deref(), Some(words));

    open(&mut lapce, "b.txt", None);
    edited(&mut lapce, "b.txt");
    let fixture = lapce.fixture.clone();
    lapce.wait_until("the server hears of the window's own", || {
        let all = fixture.server_received();
        all.iter().any(|m| m["method"] == "textDocument/didChange")
    });
    for name in ["low/a.txt", "low/b.txt", "low/only-low.txt"] {
        assert_eq!(heard(&lapce, name), [""; 0], "{name}");
    }
    let of_a = heard(&lapce, "/a.txt");
    assert!(of_a.iter().any(|of| of == "definition"), "{of_a:?}");
}

pub fn a_tab_names_the_work_of_another_worktree() {
    let mut lapce = Lapce::start(with_low(files(&["a.txt"], &[])));
    open(&mut lapce, "a.txt", None);
    let has = |name: &str| {
        let tab = format!("Tab \"{name}\"");
        move |outline: &str| has_node(outline, &tab)
    };
    lapce.wait_for("its own by its name alone", has("a.txt"));
    open(&mut lapce, "low/a.txt", None);
    lapce.wait_for("that of low", has("a.txt (low)"));
    let low = path_of(&lapce, "low");
    git_in(&low, &["switch", "--quiet", "-c", "a-name-of-many-letters"]);
    lapce.wait_for("its new branch", has("a.txt (a-name-of-many-le…)"));
    lapce.wait_for("its own as before", has("a.txt"));
}

pub fn a_comment_belongs_to_the_work_of_its_text() {
    let mut lapce = Lapce::start(with_low(files(&["a.txt"], &["b.txt"])));
    turn_on(&mut lapce);
    wait_for_the_work(&mut lapce);
    open(&mut lapce, "b.txt", Some(20));
    write(&mut lapce, "own");
    open(&mut lapce, "low/b.txt", Some(30));
    write(&mut lapce, "low");
    assert_eq!(shown(&lapce), ["low"]);
    assert_eq!(texts(&lapce), ["own"], "of the window's own work");
    open(&mut lapce, "b.txt", None);
    assert_eq!(shown(&lapce), ["own"]);

    // What was deleted last comes back where it was, whichever text is in front.
    open(&mut lapce, "low/b.txt", None);
    let id = read_first_tab(&lapce, |tab| {
        Effect::untrack(|| {
            let comments = active(tab).comments.get().unwrap();
            comments.shown().get()[0].id.clone()
        })
    });
    read_first_tab(&lapce, move |tab| {
        Effect::untrack(|| {
            active(tab).comments.get().unwrap().work().delete(&id);
        })
    });
    lapce.settle();
    assert_eq!(shown(&lapce), [""; 0]);
    open(&mut lapce, "b.txt", None);
    press(&mut lapce, "u");
    assert_eq!(texts(&lapce), ["own"]);
    open(&mut lapce, "low/b.txt", None);
    assert_eq!(shown(&lapce), ["low"]);

    // Another branch there has others, and an open box closes with its own.
    write(&mut lapce, " more");
    assert_eq!(shown(&lapce), ["low more"]);
    press(&mut lapce, "c");
    let low = path_of(&lapce, "low");
    git_in(&low, &["switch", "--quiet", "--detach"]);
    git_in(&low, &["switch", "--quiet", "-c", "other", "HEAD~0"]);
    lapce.wait_until_app("none", |lapce| shown(lapce).is_empty());
    assert!(!crate::comment_box::is_open(&lapce));
    git_in(&low, &["switch", "--quiet", "low"]);
    lapce.wait_until_app("those of low", |lapce| shown(lapce) == ["low more"]);
    open(&mut lapce, "b.txt", None);
    assert_eq!(shown(&lapce), ["own"]);

    // A start knows of each again.
    open(&mut lapce, "low/b.txt", None);
    let mut lapce = restart(lapce);
    wait_for(&mut lapce, "low/b.txt");
    lapce.wait_until_app("its own", |lapce| shown(lapce) == ["low more"]);
}

pub fn the_note_of_another_worktree_goes_to_its_window_tab() {
    let mut lapce = Lapce::start(with_low(files(&["a.txt"], &["b.txt"])));
    turn_on(&mut lapce);
    wait_for_the_work(&mut lapce);
    open(&mut lapce, "low/b.txt", Some(30));
    write(&mut lapce, "from here");
    let tabs = |lapce: &Lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            let window = windows.values().next().unwrap();
            let folders = window.window_tabs.get_untracked();
            let folders = folders.iter().map(|(_, tab)| {
                let folder = tab.workspace.path.as_ref().unwrap();
                folder.file_name().unwrap().to_string_lossy().into_owned()
            });
            (folders.collect::<Vec<_>>(), window.active.get_untracked())
        })
    };
    let own = tabs(&lapce).0[0].clone();
    for _ in 0..2 {
        with_first_tab(&mut lapce, |tab| tab.common.focus.set(Focus::Workbench));
        lapce.press_key("F12", &[]);
        lapce.settle();
        assert_eq!(lapce_focus(&lapce), Focus::Workbench);
        lapce.click_node("Button \"Open in New Window Tab\"");
        lapce.settle();
        assert_eq!(tabs(&lapce), (vec![own.clone(), "low".to_string()], 1));
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            windows.values().next().unwrap().active.set(0);
        });
        lapce.settle();
    }
    // The same comments are there.
    lapce.wait_until_app("those of low in its own window tab", |lapce| {
        lapce.with_app(|app| {
            let windows = app.windows.get_untracked();
            let window = windows.values().next().unwrap();
            let (_, tab) = window.window_tabs.get_untracked()[1].clone();
            Effect::untrack(|| {
                let all = tab.review.comments().and_then(|all| all.all().get());
                all.is_some_and(|all| {
                    all.iter().map(|of| of.text.as_str()).eq(["from here"])
                })
            })
        })
    });
}
