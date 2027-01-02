//! Which tab is in front as another one is closed.

use floem::reactive::{SignalGet, SignalWith};
use lapce_app::{
    command::InternalCommand,
    editor_tab::{EditorTabChild, EditorTabData},
    main_split::TabCloseKind,
    window_tab::{Focus, WindowTabData},
};

use crate::{
    driver::{Fixture, Lapce, bounds, find_node, has_node, nodes},
    tests::{
        give_answer, lapce_focus, open_confirmed, read_first_tab, turn_wheel,
        with_first_tab,
    },
};

/// The letter that a tab's file is called by.
fn letter(tab: &WindowTabData, child: &EditorTabChild) -> char {
    let EditorTabChild::Editor(id) = child else {
        panic!("a file's tab");
    };
    let editor = tab.main_split.editors.editor_untracked(*id).unwrap();
    let content = editor.doc().content.get_untracked();
    let name = content.path().unwrap().file_stem().unwrap();
    name.to_str().unwrap().chars().next().unwrap()
}

/// The tabs of each split, the one in front as a capital, from the left split to the right.
fn tabs(lapce: &Lapce) -> Vec<String> {
    read_first_tab(lapce, |tab| {
        let of_split = |split: &EditorTabData| {
            let children = split.children.iter().enumerate();
            let text = children.map(|(at, (_, _, child))| {
                let letter = letter(tab, child);
                match at == split.active {
                    true => letter.to_ascii_uppercase(),
                    false => letter,
                }
            });
            (split.layout_rect.x0, text.collect::<String>())
        };
        let splits = tab.main_split.editor_tabs.get_untracked();
        let mut splits: Vec<_> = splits
            .values()
            .map(|s| s.with_untracked(of_split))
            .collect();
        splits.sort_by(|a, b| a.0.total_cmp(&b.0));
        splits.into_iter().map(|(_, text)| text).collect()
    })
}

/// The file with the focus, its caret and how far it is scrolled.
fn place(lapce: &Lapce) -> (char, usize, f64) {
    assert_eq!(lapce_focus(lapce), Focus::Workbench);
    read_first_tab(lapce, |tab| {
        let editor = tab.main_split.active_editor.get_untracked().unwrap();
        let content = editor.doc().content.get_untracked();
        let name = content.path().unwrap().file_stem().unwrap().to_owned();
        let letter = name.to_str().unwrap().chars().next().unwrap();
        let caret = editor.cursor().with_untracked(|c| c.offset());
        (letter, caret, editor.viewport().get_untracked().y0)
    })
}

/// The files a to e in tabs, c in front with its caret and its text away from the start.
fn five_files() -> Lapce {
    let text: String = (0..200).map(|line| format!("line {line}\n")).collect();
    let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];
    let files = names.iter().fold(Fixture::new(), |f, n| f.file(n, &text));
    let mut lapce = Lapce::start(files);
    for name in names {
        open_confirmed(&mut lapce, name);
    }
    lapce.settle();
    front(&mut lapce, "c.txt");
    let (x, y, ..) = find_node(&lapce.snapshot(), "Tab \"c.txt\"")
        .and_then(bounds)
        .unwrap();
    turn_wheel(&lapce, x + 100.0, y + 200.0, 0.0, -20.0);
    lapce.settle();
    lapce.click_at(x + 100.0, y + 200.0);
    lapce.settle();
    assert_eq!(tabs(&lapce), ["abCde"]);
    let (letter, caret, top) = place(&lapce);
    assert!(letter == 'c' && caret > 0 && top > 0.0, "{caret} {top}");
    lapce
}

/// Clicks the tab of `name` with `button`.
fn click_tab(lapce: &mut Lapce, name: &str, button: &str) {
    let tab =
        find_node(&lapce.snapshot(), &format!("Tab {name:?}")).and_then(bounds);
    let (x, y, _, height) = tab.unwrap();
    lapce.click_at_with(button, x + 20.0, y + height / 2.0);
    lapce.settle();
}

fn front(lapce: &mut Lapce, name: &str) {
    click_tab(lapce, name, "primary");
}

/// Clicks the button in the tab of `name` that closes it.
pub fn click_close(lapce: &mut Lapce, name: &str) {
    let outline = lapce.snapshot();
    let tab = find_node(&outline, &format!("Tab {name:?}")).and_then(bounds);
    let (left, top, width, height) = tab.unwrap();
    let button = nodes(&outline)
        .filter(|node| node.starts_with("Button \"Close\""))
        .filter_map(bounds)
        .map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0))
        .find(|(x, y)| {
            (left..left + width).contains(x) && (top..top + height).contains(y)
        });
    let (x, y) = button.expect("a button in the tab");
    lapce.click_at(x, y);
    lapce.settle();
}

/// Does what an entry of the menu on the tab of `letter` does: Close, or one of `kind`.
fn close_by_menu(lapce: &mut Lapce, of: char, kind: Option<TabCloseKind>) {
    with_first_tab(lapce, move |tab| {
        for (editor_tab_id, split) in tab.main_split.editor_tabs.get_untracked() {
            for (_, _, child) in split.get_untracked().children {
                if letter(tab, &child) != of {
                    continue;
                }
                let command = match kind {
                    None => InternalCommand::EditorTabChildClose {
                        editor_tab_id,
                        child,
                    },
                    Some(kind) => InternalCommand::EditorTabCloseByKind {
                        editor_tab_id,
                        child,
                        kind,
                    },
                };
                tab.common.internal_command.send(command);
                return;
            }
        }
    });
    lapce.settle();
}

/// Types at the start of the files of `letters`, wherever their tabs are.
fn leave_unsaved(lapce: &mut Lapce, letters: &'static str) {
    use lapce_core::{
        cursor::CursorAffinity, editor::EditType, selection::Selection,
    };
    with_first_tab(lapce, move |tab| {
        for split in tab.main_split.editor_tabs.get_untracked().values() {
            for (_, _, child) in split.get_untracked().children {
                if !letters.contains(letter(tab, &child)) {
                    continue;
                }
                let EditorTabChild::Editor(id) = child else {
                    continue;
                };
                let editor = tab.main_split.editors.editor_untracked(id).unwrap();
                let start = Selection::region(0, 0, CursorAffinity::Backward);
                let edit = (start, "MINE ");
                editor.doc().do_raw_edit(&[edit], EditType::InsertChars);
            }
        }
    });
    lapce.settle();
}

pub fn a_tab_closed_by_its_button_leaves_the_one_in_front() {
    let mut lapce = five_files();
    let was = place(&lapce);
    for (name, left) in [("a.txt", "bCde"), ("d.txt", "bCe"), ("e.txt", "bC")] {
        click_close(&mut lapce, name);
        assert_eq!(tabs(&lapce), [left]);
        assert_eq!(place(&lapce), was, "{name} is closed");
    }
    click_close(&mut lapce, "c.txt");
    assert_eq!(
        (&tabs(&lapce)[..], place(&lapce).0),
        (&["B".into()][..], 'b')
    );
}

pub fn a_tab_closed_by_a_middle_click_leaves_the_one_in_front() {
    let mut lapce = five_files();
    let was = place(&lapce);
    for (name, left) in [("b.txt", "aCde"), ("d.txt", "aCe")] {
        click_tab(&mut lapce, name, "middle");
        assert_eq!(tabs(&lapce), [left]);
        assert_eq!(place(&lapce), was, "{name} is closed");
    }
    click_tab(&mut lapce, "c.txt", "middle");
    assert_eq!(tabs(&lapce), ["aE"]);
    assert_eq!(place(&lapce).0, 'e');
}

pub fn a_tab_closed_by_its_menu_leaves_the_one_in_front() {
    let mut lapce = five_files();
    let was = place(&lapce);
    for (name, of, left) in [("a.txt", 'a', "bCde"), ("e.txt", 'e', "bCd")] {
        click_tab(&mut lapce, name, "secondary");
        assert_eq!(place(&lapce), was, "the menu of {name}");
        lapce.press_key("Escape", &[]);
        lapce.settle();
        close_by_menu(&mut lapce, of, None);
        assert_eq!(tabs(&lapce), [left]);
        assert_eq!(place(&lapce), was, "{name} is closed");
    }
}

pub fn closing_the_others_leaves_the_tab_in_front() {
    let mut lapce = five_files();
    let was = place(&lapce);
    close_by_menu(&mut lapce, 'c', Some(TabCloseKind::CloseOther));
    assert_eq!(tabs(&lapce), ["C"]);
    assert_eq!(place(&lapce), was);
}

pub fn closing_the_others_brings_the_tab_that_stays_to_the_front() {
    let mut lapce = five_files();
    leave_unsaved(&mut lapce, "ae");
    close_by_menu(&mut lapce, 'b', Some(TabCloseKind::CloseOther));
    assert_eq!(tabs(&lapce), ["aBe"], "two are kept");
    assert_eq!(place(&lapce).0, 'b');
}

pub fn closing_those_on_one_side_leaves_the_tab_in_front() {
    use TabCloseKind::{CloseToLeft, CloseToRight};
    let mut lapce = five_files();
    let was = place(&lapce);
    for (of, kind, left) in [
        ('d', CloseToRight, "abCd"),
        ('b', CloseToLeft, "bCd"),
        ('c', CloseToRight, "bC"),
        ('c', CloseToLeft, "C"),
    ] {
        close_by_menu(&mut lapce, of, Some(kind));
        assert_eq!(tabs(&lapce), [left], "beside {of}");
        assert_eq!(place(&lapce), was, "beside {of}");
    }
}

pub fn the_tab_in_front_closed_with_those_on_one_side_brings_the_one_beside_them() {
    use TabCloseKind::{CloseToLeft, CloseToRight};
    let mut lapce = five_files();
    close_by_menu(&mut lapce, 'd', Some(CloseToLeft));
    assert_eq!(tabs(&lapce), ["De"]);
    front(&mut lapce, "e.txt");
    close_by_menu(&mut lapce, 'd', Some(CloseToRight));
    assert_eq!(tabs(&lapce), ["D"]);
    assert_eq!(place(&lapce).0, 'd');
}

pub fn the_tab_in_front_closed_by_a_key_brings_its_neighbour() {
    let mut lapce = five_files();
    for (left, of) in [("abDe", 'd'), ("abE", 'e'), ("aB", 'b')] {
        lapce.press_command_key("w", &[]);
        lapce.settle();
        assert_eq!(tabs(&lapce), [left]);
        assert_eq!(place(&lapce).0, of);
    }
}

pub fn a_tab_closed_after_the_question_leaves_the_one_in_front() {
    let mut lapce = five_files();
    leave_unsaved(&mut lapce, "ae");
    let was = place(&lapce);
    for (name, left) in [("a.txt", "bCde"), ("e.txt", "bCd")] {
        click_close(&mut lapce, name);
        assert!(has_node(&lapce.snapshot(), "AlertDialog"), "{name}");
        give_answer(&mut lapce, "Don't Save");
        assert_eq!(tabs(&lapce), [left]);
        assert_eq!(place(&lapce), was, "{name} is closed");
    }
}

/// Of several to be closed the last with unsaved text is asked about, and the others stay.
pub fn tabs_that_are_kept_leave_the_one_in_front() {
    let mut lapce = five_files();
    leave_unsaved(&mut lapce, "ae");
    let was = place(&lapce);
    close_by_menu(&mut lapce, 'c', Some(TabCloseKind::CloseOther));
    assert_eq!(tabs(&lapce), ["aCe"]);
    give_answer(&mut lapce, "Cancel");
    assert_eq!(tabs(&lapce), ["aCe"]);
    assert_eq!(place(&lapce), was);
}

pub fn a_tab_closed_in_a_split_leaves_the_focus_in_the_other() {
    let mut lapce = five_files();
    lapce.run_command("Split Vertical");
    lapce.settle();
    assert_eq!(tabs(&lapce), ["abCde", "C"]);
    let was = place(&lapce);
    let active = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            tab.main_split.active_editor_tab.get_untracked()
        })
    };
    let split = active(&lapce);
    click_close(&mut lapce, "a.txt");
    assert_eq!(tabs(&lapce), ["bCde", "C"]);
    assert_eq!((active(&lapce), place(&lapce)), (split, was));
    // The others are out of the narrow strip.
    for (of, left) in [('b', "Cde"), ('e', "Cd")] {
        close_by_menu(&mut lapce, of, None);
        assert_eq!(tabs(&lapce), [left, "C"]);
        assert_eq!((active(&lapce), place(&lapce)), (split, was));
    }
}

pub fn a_closed_files_tab_drops_its_buffer_and_tells_the_language_server() {
    use std::sync::mpsc;

    use lapce_rpc::proxy::{ProxyRequest, ProxyResponse};

    use crate::language_server::Script;

    let fixture = Fixture::new()
        .file("a.txt", "alpha\n")
        .file("b.txt", "beta\n")
        .language_server(Script::new());
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.txt");
    open_confirmed(&mut lapce, "b.txt");
    front(&mut lapce, "a.txt");

    let path = lapce.fixture.workspace().join("a.txt");
    let uri = url::Url::from_file_path(&path).unwrap().to_string();
    let fixture_ref = lapce.fixture.clone();
    let count_sent = move |method: &str| {
        fixture_ref
            .server_received()
            .into_iter()
            .filter(|m| {
                m["method"] == format!("textDocument/{method}")
                    && m["params"]["textDocument"]["uri"] == uri
            })
            .count()
    };
    let proxy_open_files = |lapce: &Lapce| -> Vec<String> {
        let proxy = read_first_tab(lapce, |tab| tab.common.proxy.clone());
        let (tx, rx) = mpsc::channel();
        proxy.request_async(ProxyRequest::GetOpenFilesContent {}, move |res| {
            let _ = tx.send(res);
        });
        match rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap() {
            Ok(ProxyResponse::GetOpenFilesContentResponse { items }) => {
                items.into_iter().map(|i| i.uri.to_string()).collect()
            }
            other => panic!("unexpected response: {other:?}"),
        }
    };
    let has_doc = |lapce: &Lapce, p: &std::path::Path| {
        let p = p.to_path_buf();
        read_first_tab(lapce, move |tab| {
            tab.main_split
                .docs
                .with_untracked(|docs| docs.contains_key(&p))
        })
    };

    lapce.wait_until("a.txt opened in server", || count_sent("didOpen") == 1);
    assert!(has_doc(&lapce, &path));
    assert!(
        proxy_open_files(&lapce)
            .iter()
            .any(|u| u.ends_with("/a.txt"))
    );

    // Split so a.txt is shown in two tabs; closing one must keep it open.
    lapce.run_command("Split Vertical");
    lapce.settle();
    assert_eq!(tabs(&lapce), ["Ab", "A"]);
    lapce.press_command_key("w", &[]);
    lapce.settle();
    assert_eq!(tabs(&lapce), ["B", "A"]);
    assert!(has_doc(&lapce, &path));
    assert!(
        proxy_open_files(&lapce)
            .iter()
            .any(|u| u.ends_with("/a.txt"))
    );
    assert_eq!(count_sent("didClose"), 0);

    // Closing the last tab of a.txt drops it from app, proxy, and language server.
    close_by_menu(&mut lapce, 'a', None);
    assert_eq!(tabs(&lapce), ["B"]);
    assert!(!has_doc(&lapce, &path));
    lapce.wait_until("a.txt closed in server", || count_sent("didClose") == 1);
    assert!(
        !proxy_open_files(&lapce)
            .iter()
            .any(|u| u.ends_with("/a.txt"))
    );

    // Reopening after an external edit loads the new disk content and reopens in LSP.
    std::fs::write(&path, "updated\n").unwrap();
    open_confirmed(&mut lapce, "a.txt");
    lapce.wait_until("a.txt reopened in server", || count_sent("didOpen") == 2);
    assert_eq!(lapce.document_text("a.txt").as_deref(), Some("updated\n"));
}
