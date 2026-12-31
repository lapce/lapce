//! Changes are marked as reviewed in a difference, and a person goes from one to the next.

use std::collections::BTreeSet;

use floem::{
    kurbo::Vec2,
    menu::items::MenuItemKind,
    reactive::{Effect, SignalGet, SignalUpdate, SignalWith},
    views::editor::visual_line::RVLine,
};
use lapce_app::{
    command::{InternalCommand, LapceWorkbenchCommand},
    config::color::LapceColor,
    editor::{
        diff_rows::Side::{self, Left, Right},
        unified::DiffView,
    },
    panel::kind::PanelKind,
    review::{
        Step,
        diff_marks::LineMark,
        mark::{Lines, Reviewed},
        reviewed::Whole,
    },
    window_tab::{Focus, WindowTabData},
};

use crate::{
    changes::make_tree,
    comment_box::{kept, point_of, press, put, texts, wait_for_the_work},
    comment_list::{caret, press_together},
    driver::{Fixture, Lapce, bounds, find_node, has_node},
    review_files::{
        files, go_to, kinds, line_height, open_changes, path_of, text, turn_off,
        wait_for_kind, wait_for_the_answer,
    },
    review_on::{active, has_words, send, start, turn_on},
    tests::{
        Screenshot, close_focused_editor, git_in, lapce_focus, read_first_tab,
        resized_window_layout, with_first_tab,
    },
    unified::{
        active_diff, open_from_the_list, put_caret, put_caret_on, seat, show_as,
    },
};

use Reviewed::{All, None as Open, Part};

fn reading(fixture: Fixture) -> Lapce {
    let mut lapce = start(fixture);
    resized_window_layout(&mut lapce, 1200, 900);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    wait_for_the_work(&mut lapce);
    lapce.wait_until_app("the marks", |lapce| {
        read_first_tab(lapce, |tab| {
            Effect::untrack(|| {
                let marks = tab.review.marks();
                marks.is_some_and(|marks| marks.all().with(Option::is_some))
            })
        })
    });
    lapce
}

pub fn open(lapce: &mut Lapce, name: &'static str) {
    open_from_the_list(lapce, name);
    wait_for_kind(lapce, name, true);
    known(lapce);
}

/// Waits till the marks of the difference in front are worked out.
fn known(lapce: &mut Lapce) {
    lapce.wait_until_app("the marks of the file", |lapce| {
        read_first_tab(lapce, |tab| {
            Effect::untrack(|| {
                active_diff(tab)
                    .marks()
                    .is_some_and(|marks| marks.is_known())
            })
        })
    });
    lapce.settle();
}

/// How far each change of the difference in front is reviewed.
fn reviewed(lapce: &Lapce) -> Vec<Reviewed> {
    read_first_tab(lapce, |tab| {
        Effect::untrack(|| {
            let marks = active_diff(tab).marks().expect("its marks");
            marks.reviewed().to_vec()
        })
    })
}

#[track_caller]
fn is_reviewed(lapce: &mut Lapce, wanted: &[Reviewed]) {
    let of = wanted.to_vec();
    lapce.wait_until_app(&format!("{wanted:?}"), move |lapce| reviewed(lapce) == of);
    lapce.settle();
}

fn note(lapce: &Lapce) -> Option<String> {
    read_first_tab(lapce, |tab| {
        let note = tab.common.caret_note.get_untracked();
        note.map(|note| note.why.words().into_owned())
    })
}

fn name(lapce: &Lapce) -> String {
    read_first_tab(lapce, |tab| {
        let path = tab.main_split.active_path().unwrap_or_default();
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    })
}

type Line = (String, Side, usize);

/// The changed lines that are wholly in view.
fn in_sight(lapce: &Lapce) -> BTreeSet<Line> {
    let name = name(lapce);
    read_first_tab(lapce, move |tab| {
        Effect::untrack(|| {
            let diff = active_diff(tab);
            let Some(marks) = diff.marks() else {
                return BTreeSet::new();
            };
            let changes = marks.changes();
            let mut seen = BTreeSet::new();
            for editor in diff.editors() {
                let view = editor.viewport().get();
                if view.height() == 0.0 || !diff.shows(editor.id()) {
                    continue;
                }
                let height = editor.common.config.get().editor.line_height() as f64;
                for change in changes.all() {
                    for side in Side::BOTH {
                        for line in change.lines[side as usize].clone() {
                            let own = match editor.doc().both() {
                                Some(both) => both.table.line_of(side, line),
                                None if editor.diff_rows().unwrap().1 == side => {
                                    Some(line)
                                }
                                None => None,
                            };
                            let row = own.and_then(|own| {
                                editor.drawn_row(RVLine::new(own, 0))
                            });
                            let Some(row) = row else { continue };
                            let top = row as f64 * height;
                            if top > view.y0 - 1.5 && top + height < view.y1 + 1.5 {
                                seen.insert((name.clone(), side, line));
                            }
                        }
                    }
                }
            }
            seen
        })
    })
}

fn marked(lapce: &Lapce) -> BTreeSet<Line> {
    let name = name(lapce);
    read_first_tab(lapce, move |tab| {
        Effect::untrack(|| {
            let marks = active_diff(tab).marks().unwrap();
            let changes = marks.changes();
            let lines = changes.all().iter().flat_map(|change| {
                Side::BOTH.map(|side| {
                    change.lines[side as usize]
                        .clone()
                        .map(move |line| (side, line))
                })
            });
            let marked = lines.flatten().filter(|(side, line)| {
                marks.of_line(*side, *line)
                    == lapce_app::review::diff_marks::LineMark::Reviewed
            });
            marked
                .map(|(side, line)| (name.clone(), side, line))
                .collect()
        })
    })
}

fn numbered(word: &str, lines: usize) -> String {
    (0..lines).map(|n| format!("{word} {n}\n")).collect()
}

/// By `r` alone: a change that is higher than the window, one of a single line, a file of removed
/// lines alone, a new file and a deleted one.
fn go_through_a_review(view: DiffView) {
    let alike = numbered("alike", 60);
    let high = format!("{alike}{}{alike}one more\n", numbered("high", 130));
    let cut = format!("{alike}{alike}");
    let fixture = Fixture::new()
        .file("a_high.txt", &format!("{alike}{alike}"))
        .file(
            "b_cut.txt",
            &format!("{alike}{}{alike}", numbered("cut", 90)),
        )
        .file("c_gone.txt", &numbered("gone", 70))
        .git("main", &[("a_high.txt", &high), ("b_cut.txt", &cut)]);
    let folder = fixture.workspace();
    std::fs::write(folder.join("d_new.txt"), numbered("new", 100)).unwrap();
    std::fs::remove_file(folder.join("c_gone.txt")).unwrap();
    let mut lapce = reading(fixture);
    show_as(&mut lapce, view);
    open(&mut lapce, "a_high.txt");
    let mut seen = BTreeSet::new();
    let mut names = Vec::new();
    let mut steps = 0;
    loop {
        known(&mut lapce);
        seen.extend(in_sight(&lapce));
        let marked = marked(&lapce);
        let unseen: Vec<_> = marked.difference(&seen).collect();
        assert!(unseen.is_empty(), "{view:?}: {unseen:?}");
        if names.last() != Some(&name(&lapce)) {
            names.push(name(&lapce));
        }
        // It asserts that the caret is in view.
        seat(&lapce);
        press(&mut lapce, "r");
        lapce.settle();
        steps += 1;
        assert!(steps < 40, "{view:?} {names:?} {:?}", seat(&lapce));
        if note(&lapce).is_some() {
            break;
        }
    }
    assert_eq!(note(&lapce).as_deref(), Some("All 4 files are reviewed."));
    assert_eq!(
        names,
        ["a_high.txt", "b_cut.txt", "c_gone.txt", "d_new.txt"],
        "{view:?}"
    );
    for name in ["a_high.txt", "b_cut.txt", "c_gone.txt", "d_new.txt"] {
        open(&mut lapce, name);
        let all = reviewed(&lapce);
        assert!(
            !all.is_empty() && all.iter().all(|of| *of == All),
            "{all:?}"
        );
    }
}

pub fn r_goes_through_a_whole_review_side_by_side() {
    go_through_a_review(DiffView::SideBySide);
}

pub fn r_goes_through_a_whole_review_in_one_column() {
    go_through_a_review(DiffView::Unified);
}

pub fn r_goes_through_a_whole_review_in_the_full_file() {
    go_through_a_review(DiffView::FullFile);
}

fn sees(lapce: &mut Lapce, node: &str) -> bool {
    let outline = lapce.snapshot();
    find_node(&outline, node).is_some()
}

fn view_of(lapce: &Lapce) -> (f64, f64) {
    read_first_tab(lapce, |tab| {
        let view = active(tab).viewport().get_untracked();
        (view.y0, view.height())
    })
}

/// `a.txt` is in front, in one of the views, of a review of these files.
fn reading_a(fixture: Fixture, view: DiffView) -> Lapce {
    let mut lapce = reading(fixture);
    show_as(&mut lapce, view);
    open(&mut lapce, "a.txt");
    lapce
}

const WRAPPED: &str = "[editor]\nwrap-style = \"editor-width\"\n";

/// Each press goes on by less than what is in view, and the change is marked at the last alone.
fn go_through_a_wrapped_line(view: DiffView) {
    let long = |word: &str| format!("{}\n", format!("{word} ").repeat(1500));
    let new = format!("{}{}{}", numbered("a", 5), long("new"), numbered("b", 80));
    let old = format!("{}old\n{}", numbered("a", 5), numbered("b", 80));
    let fixture = Fixture::new()
        .settings(WRAPPED)
        .file("a.txt", &old)
        .git("main", &[("a.txt", &new)]);
    let mut lapce = reading_a(fixture, view);
    let mut steps = 0;
    loop {
        let (top, height) = view_of(&lapce);
        press(&mut lapce, "r");
        steps += 1;
        if note(&lapce).is_some() {
            break;
        }
        assert_eq!(reviewed(&lapce), [Open], "{steps}");
        let (now, _) = view_of(&lapce);
        assert!(now > top && now < top + height, "{steps}: {top} {now}");
        seat(&lapce);
        assert!(steps < 20);
    }
    assert!(steps > 2, "it has more rows than the window: {steps}");
    is_reviewed(&mut lapce, &[All]);
}

pub fn r_goes_through_a_long_wrapped_line_side_by_side() {
    go_through_a_wrapped_line(DiffView::SideBySide);
}

pub fn r_goes_through_a_long_wrapped_line_in_one_column() {
    go_through_a_wrapped_line(DiffView::Unified);
}

pub fn r_goes_through_a_long_wrapped_line_in_the_full_file() {
    go_through_a_wrapped_line(DiffView::FullFile);
}

fn write(lapce: &mut Lapce, name: &'static str, text: String) {
    std::fs::write(path_of(lapce, name), &text).unwrap();
    lapce.wait_until_app("the new text", move |lapce| {
        let text = text.clone();
        read_first_tab(lapce, move |tab| {
            active_diff(tab).right.text().to_string() == text
        })
    });
    known(lapce);
}

/// An agent writes into a change that is marked, one that is marked in part, and one that has not
/// been in sight.
pub fn what_an_agent_writes_is_open_again() {
    let new = |at_20: &str, at_150: &str| {
        let line = |n: usize| match n {
            20 => at_20.to_string(),
            150 => at_150.to_string(),
            _ => format!("a.txt {n}\n"),
        };
        (1..=200).map(line).collect::<String>()
    };
    let [one, two] = ["one\ntwo\nthree\n", "other\n"];
    let fixture = Fixture::new()
        .file("a.txt", &text("a.txt", false))
        .git("main", &[("a.txt", &new(one, two))]);
    let mut lapce = reading_a(fixture, DiffView::FullFile);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    assert_eq!(seat(&lapce).line, 150);
    put_caret_on(&mut lapce, Right, 1, 0);
    write(&mut lapce, "a.txt", new("one\ntwo\nbut\nthree\n", two));
    is_reviewed(&mut lapce, &[Part, Open]);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[Part, Open]);
    assert_eq!((seat(&lapce).side, seat(&lapce).line), (Left, 20));
    write(&mut lapce, "a.txt", new("one\ntwo\nand\nthree\n", two));
    is_reviewed(&mut lapce, &[Part, Open]);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    write(&mut lapce, "a.txt", new("all\nof\nit\n", two));
    is_reviewed(&mut lapce, &[Part, Open]);
}

/// The key comes before Lapce has the text that was written.
pub fn a_key_marks_what_was_in_sight_and_not_what_came_since() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    let path = path_of(&lapce, "a.txt");
    let newer = text("a.txt", true).replace("a.txt new 20", "newer");
    std::fs::write(path, &newer).unwrap();
    lapce.press_key("r", &[]);
    lapce.wait_until_app("the new text", move |lapce| {
        let newer = newer.clone();
        read_first_tab(lapce, move |tab| {
            active_diff(tab).right.text().to_string() == newer
        })
    });
    known(&mut lapce);
    let first = reviewed(&lapce)[0];
    assert_ne!(first, All);
}

/// The caret is at the end of a high change, all of which was in sight, as its begin is written.
pub fn r_goes_back_to_a_line_that_is_written_since() {
    let alike = numbered("alike", 30);
    let new = |third: &str| {
        let high = numbered("high", 100).replace("high 3\n", third);
        format!("{alike}{high}{alike}")
    };
    let fixture = Fixture::new()
        .file("a.txt", &format!("{alike}{alike}"))
        .git("main", &[("a.txt", &new("high 3\n"))]);
    let mut lapce = reading_a(fixture, DiffView::SideBySide);
    for line in (31..=130).step_by(9) {
        put_caret(&mut lapce, Right, line, 0);
    }
    put_caret(&mut lapce, Right, 130, 0);
    write(&mut lapce, "a.txt", new("written\n"));
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[Open]);
    assert_eq!(seat(&lapce).line, 34);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All]);
}

/// They stood above the change as it was gone through, and belong to it now.
pub fn r_goes_back_to_lines_that_were_in_sight_and_are_removed_since() {
    let alike = |lines: std::ops::RangeInclusive<usize>| {
        lines.map(|n| format!("alike {n}\n")).collect::<String>()
    };
    let new = |last: usize| {
        let new = numbered("new", 100);
        format!("{}{new}{}", alike(1..=last), alike(45..=60))
    };
    let fixture = Fixture::new()
        .file("a.txt", &alike(1..=60))
        .git("main", &[("a.txt", &new(44))]);
    let mut lapce = reading_a(fixture, DiffView::SideBySide);
    let has_removed = |lapce: &Lapce| (42..=44).all(|n| view_has(lapce, Left, n));
    assert!(has_removed(&lapce));
    press(&mut lapce, "r");
    press(&mut lapce, "r");
    assert!(!view_has(&lapce, Left, 44));
    is_reviewed(&mut lapce, &[Open]);
    write(&mut lapce, "a.txt", new(41));
    is_reviewed(&mut lapce, &[Open]);
    let mut was_shown = view_has(&lapce, Left, 44);
    assert!(!was_shown);
    for _ in 0..9 {
        press(&mut lapce, "r");
        lapce.settle();
        was_shown |= has_removed(&lapce);
        if reviewed(&lapce) == [All] {
            break;
        }
    }
    is_reviewed(&mut lapce, &[All]);
    assert!(was_shown);
}

/// A mark, a deleted comment and a mark, from another file.
pub fn u_takes_back_what_was_done_last_through_all_files() {
    let mut lapce =
        reading_a(files(&["a.txt", "b.txt", "c.txt"], &[]), DiffView::Unified);
    put(&mut lapce, DiffView::Unified, Right, 18);
    press(&mut lapce, "c");
    lapce.type_text("one");
    press(&mut lapce, "Escape");
    put(&mut lapce, DiffView::Unified, Right, 20);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    let id = kept(&lapce)[0].id.clone();
    read_first_tab(&lapce, move |tab| tab.common.commented.delete(&id));
    lapce.settle();
    assert_eq!(texts(&lapce), [""; 0]);
    open(&mut lapce, "b.txt");
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    open(&mut lapce, "c.txt");

    press(&mut lapce, "u");
    assert_eq!(texts(&lapce), [""; 0]);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_eq!(texts(&lapce), ["one"]);
    assert_eq!(note(&lapce), None);
    open(&mut lapce, "b.txt");
    is_reviewed(&mut lapce, &[Open, Open]);
    open(&mut lapce, "a.txt");
    is_reviewed(&mut lapce, &[All, Open]);
    press(&mut lapce, "u");
    is_reviewed(&mut lapce, &[Open, Open]);
    press(&mut lapce, "u");
    assert_eq!(note(&lapce).as_deref(), Some("Nothing to undo."));
}

/// Beside the other side of a difference, whose caret stays where it is. So is its number.
pub fn the_current_line_is_lit_on_the_side_with_the_keys() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::SideBySide);
    let color = read_first_tab(&lapce, |tab| {
        let config = tab.common.config.get_untracked();
        let color = config.color(LapceColor::EDITOR_CURRENT_LINE).to_rgba8();
        [color.r, color.g, color.b]
    });
    // Of each editor in view: whether the row of its caret is lit, and whether its number is.
    let are_lit = |lapce: &mut Lapce| {
        let places = read_first_tab(lapce, |tab| {
            Effect::untrack(|| {
                let diff = active_diff(tab);
                let shown = diff.editors().map(|editor| {
                    let view = editor.viewport().get();
                    if view.height() == 0.0 || !diff.shows(editor.id()) {
                        return None;
                    }
                    let height = line_height(editor);
                    let offset = editor.cursor().with(|cursor| cursor.offset());
                    let line = editor.editor.line_of_offset(offset);
                    let row = editor.drawn_row(RVLine::new(line, 0)).unwrap() as f64;
                    let origin = editor.window_origin().get();
                    let y = origin.y + row * height - view.y0;
                    Some((origin.x, origin.x + view.width() * 0.8, y, height))
                });
                shown.flatten().collect::<Vec<_>>()
            })
        });
        let shown = Screenshot::take(lapce);
        let brightest = |x: f64, y: f64, height: f64| {
            let xs = 4..50;
            let sum = |of: [u8; 3]| of.iter().map(|of| *of as u32).sum::<u32>();
            let at = |across: i32, down: i32| {
                shown.at(x - across as f64, y + down as f64).map_or(0, sum)
            };
            let all = xs.flat_map(|x| (0..height as i32).map(move |y| (x, y)));
            all.map(|(x, y)| at(x, y)).max().unwrap()
        };
        let is_lit = |(x, far, y, height): (f64, f64, f64, f64)| {
            let is_number =
                brightest(x, y, height) > brightest(x, y + height, height) + 60;
            let is_row = shown.at(far, y + height / 2.0) == Some(color);
            (is_row, is_number)
        };
        places.into_iter().map(is_lit).collect::<Vec<_>>()
    };
    let [lit, not] = [(true, true), (false, false)];
    for (side, wanted) in [
        (Right, [not, lit]),
        (Left, [lit, not]),
        (Right, [not, lit]),
        (Left, [lit, not]),
    ] {
        put(&mut lapce, DiffView::SideBySide, side, 15);
        assert_eq!(are_lit(&mut lapce), wanted, "{side:?}");
    }
    // The keys were on the left one last.
    for view in [DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, view);
        assert_eq!(are_lit(&mut lapce), [lit], "{view:?}");
    }
}

/// It is of a file that is not in front, and that has got a line at its top since.
pub fn u_goes_to_the_change_whose_mark_it_takes_back() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    let views = [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile];
    for (above, view) in views.into_iter().enumerate() {
        show_as(&mut lapce, view);
        put(&mut lapce, view, Right, 20 + above);
        press(&mut lapce, "r");
        let mut wanted = vec![Open; above.min(1)];
        wanted.extend([All, Open]);
        is_reviewed(&mut lapce, &wanted);
        let now = "above\n".repeat(above + 1) + &text("a.txt", true);
        write(&mut lapce, "a.txt", now);
        open(&mut lapce, "b.txt");
        press(&mut lapce, "u");
        wait_for_kind(&mut lapce, "a.txt", true);
        // The caret goes to one of the two lines of the change.
        let place = |lapce: &Lapce| (seat(lapce).side, seat(lapce).line);
        let lines = [(Left, 20), (Right, 21 + above)];
        lapce.wait_until_app("the change", |lapce| lines.contains(&place(lapce)));
        let at = place(&lapce);
        is_reviewed(&mut lapce, &[Open; 3]);
        press(&mut lapce, "j");
        assert_ne!(place(&lapce), at, "{view:?}: the keys are the text's");
    }
}

/// It comes before the marks of that file are known.
pub fn a_key_behind_the_file_that_u_opens_leaves_the_caret() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    for has_a_key in [false, true] {
        put(&mut lapce, DiffView::Unified, Right, 150);
        press(&mut lapce, "r");
        is_reviewed(&mut lapce, &[Open, All]);
        put(&mut lapce, DiffView::Unified, Right, 20);
        open(&mut lapce, "b.txt");
        with_first_tab(&mut lapce, move |tab| {
            let of = tab.clone();
            tab.scope.create_effect(move |was_a: Option<bool>| {
                let path = of.review.active_file().get();
                let is_a = path.is_some_and(|path| path.ends_with("a.txt"));
                if has_a_key && is_a && was_a == Some(false) {
                    of.begin_act();
                }
                is_a
            });
        });
        press(&mut lapce, "u");
        wait_for_kind(&mut lapce, "a.txt", true);
        is_reviewed(&mut lapce, &[Open, Open]);
        lapce.settle();
        assert_eq!(caret(&lapce).1 >= 150, !has_a_key, "{:?}", caret(&lapce));
    }
}

/// By the marks that it takes back, and by those that it puts back. A key right behind it stays.
pub fn u_goes_to_added_lines_that_have_moved() {
    let alike = numbered("alike", 60);
    let new = format!("first\n{alike}added\n{alike}");
    let fixture = Fixture::new()
        .file("a.txt", &format!("{alike}{alike}"))
        .file("b.txt", "old\n")
        .git("main", &[("a.txt", &new), ("b.txt", "new\n")]);
    let mut lapce = reading_a(fixture, DiffView::SideBySide);
    let is_at = |lapce: &Lapce, line: usize| {
        name(lapce) == "a.txt" && caret(lapce) == (Right, line)
    };
    put(&mut lapce, DiffView::SideBySide, Right, 62);
    lapce.click_node("CheckBox \"Change, line 62, not reviewed\"");
    is_reviewed(&mut lapce, &[Open, All]);
    write(&mut lapce, "a.txt", format!("zero\n{new}"));
    put(&mut lapce, DiffView::SideBySide, Right, 30);
    open(&mut lapce, "b.txt");
    press(&mut lapce, "u");
    lapce.wait_until_app("where the mark was", |lapce| is_at(lapce, 63));
    is_reviewed(&mut lapce, &[Open, Open]);

    lapce.click_node("CheckBox \"Change, line 63, not reviewed\"");
    is_reviewed(&mut lapce, &[Open, All]);
    lapce.click_node("CheckBox \"Change, line 63, reviewed\"");
    is_reviewed(&mut lapce, &[Open, Open]);
    write(&mut lapce, "a.txt", format!("zero\nzero\n{new}"));
    put(&mut lapce, DiffView::SideBySide, Right, 30);
    open(&mut lapce, "b.txt");
    press(&mut lapce, "u");
    lapce.wait_until_app("where the mark is", |lapce| is_at(lapce, 64));
    is_reviewed(&mut lapce, &[Open, All]);

    open(&mut lapce, "b.txt");
    press_together(&lapce, ['u', 'j']);
    lapce.settle();
    assert_eq!(name(&lapce), "b.txt");
    open(&mut lapce, "a.txt");
    is_reviewed(&mut lapce, &[Open, Open]);
}

/// In the three views, by the box at the change and that of the file.
pub fn a_box_marks_its_change_and_that_of_the_file_all() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::SideBySide);
    for view in [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile] {
        show_as(&mut lapce, view);
        put(&mut lapce, view, Right, 20);
        assert!(has_words(&lapce.snapshot(), "0 of 2"));
        lapce.click_node("CheckBox \"Change, line 20, not reviewed\"");
        is_reviewed(&mut lapce, &[All, Open]);
        assert!(has_words(&lapce.snapshot(), "1 of 2"), "{view:?}");
        assert_eq!(seat(&lapce).line, 20, "{view:?}: the caret stays");
        press(&mut lapce, "j");
        assert_ne!(seat(&lapce).line, 20, "{view:?}: the keys are the text's");
        lapce.click_node("CheckBox \"File, reviewed in part\"");
        is_reviewed(&mut lapce, &[All, All]);
        press(&mut lapce, "u");
        is_reviewed(&mut lapce, &[All, Open]);
        assert_eq!(seat(&lapce).line, 150, "{view:?}: at what is open again");
        put(&mut lapce, view, Right, 20);
        lapce.click_node("CheckBox \"Change, line 20, reviewed\"");
        is_reviewed(&mut lapce, &[Open, Open]);
        lapce.click_node("CheckBox \"File, not reviewed\"");
        is_reviewed(&mut lapce, &[All, All]);
        lapce.click_node("CheckBox \"File, reviewed\"");
        is_reviewed(&mut lapce, &[Open, Open]);
    }
}

pub fn u_puts_marks_back_that_a_box_has_taken_off() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    lapce.click_node("CheckBox \"File, not reviewed\"");
    is_reviewed(&mut lapce, &[All, All]);
    lapce.click_node("CheckBox \"File, reviewed\"");
    is_reviewed(&mut lapce, &[Open, Open]);
    press(&mut lapce, "u");
    is_reviewed(&mut lapce, &[All, All]);

    // A line that is written since gets none.
    lapce.click_node("CheckBox \"File, reviewed\"");
    is_reviewed(&mut lapce, &[Open, Open]);
    let newer = text("a.txt", true).replace("a.txt new 20", "newer");
    write(&mut lapce, "a.txt", format!("above\n{newer}"));
    press(&mut lapce, "u");
    // The removed line has its mark, and what stands in its place none.
    is_reviewed(&mut lapce, &[Open, Part, All]);
    press(&mut lapce, "u");
    is_reviewed(&mut lapce, &[Open; 3]);
    press(&mut lapce, "u");
    assert_eq!(note(&lapce).as_deref(), Some("Nothing to undo."));
}

/// The box of a high change stays in view as its first line goes.
pub fn the_box_of_a_change_stays_in_view_with_it() {
    let alike = numbered("alike", 30);
    let new = format!("{alike}{}{alike}", numbered("high", 100));
    let fixture = Fixture::new()
        .file("a.txt", &format!("{alike}{alike}"))
        .git("main", &[("a.txt", &new)]);
    let mut lapce = reading_a(fixture, DiffView::FullFile);
    let node = "CheckBox \"Change, lines 31 to 130, not reviewed\"";
    let (_, at_first, _, _) = lapce.node_bounds(node);
    put_caret_on(&mut lapce, Right, 80, 0);
    let (_, y, _, height) = lapce.node_bounds(node);
    assert!(y != at_first);
    let top = read_first_tab(&lapce, |tab| {
        active(tab).editor.window_origin.get_untracked().y
    });
    assert!((y - top).abs() < 2.0 * height, "{y} {top}");
    put_caret_on(&mut lapce, Right, 160, 0);
    lapce.settle();
    assert!(!sees(&mut lapce, node));
}

pub fn a_tick_stays_with_review_off_and_source_control_has_none() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::SideBySide);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    put_caret(&mut lapce, Right, 20, 0);
    let marked = "CheckBox \"Change, line 20, reviewed\"";
    assert!(sees(&mut lapce, marked), "{}", lapce.snapshot());
    lapce.focus_editor();
    turn_off(&mut lapce);
    assert!(sees(&mut lapce, marked));
    assert!(sees(&mut lapce, "CheckBox \"File, reviewed in part\""));
    put_caret(&mut lapce, Right, 150, 0);
    assert!(!sees(&mut lapce, "CheckBox \"Change, line 150"));
    close_all(&mut lapce);
    open_changes(&mut lapce, "a.txt");
    lapce.settle();
    for is_on in [false, true] {
        let has_marks = read_first_tab(&lapce, |tab| {
            Effect::untrack(|| active_diff(tab).marks().is_some())
        });
        assert!(!has_marks);
        assert!(!sees(&mut lapce, "CheckBox \"Change"));
        assert!(!sees(&mut lapce, "CheckBox \"File,"));
        if !is_on {
            turn_on(&mut lapce);
            wait_for_the_answer(&mut lapce);
        }
    }
}

pub fn a_file_opens_at_its_first_open_change() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    open(&mut lapce, "b.txt");
    assert_eq!(seat(&lapce).line, 20);
    close_all(&mut lapce);
    open(&mut lapce, "a.txt");
    assert_eq!(seat(&lapce).line, 150);
    close_all(&mut lapce);
    go_to(&mut lapce, "a.txt", Some(30), true);
    known(&mut lapce);
    assert_eq!(seat(&lapce).line, 30, "the line asked for");
}

/// Both take the preview tab, and a difference without marks looks for no open change.
pub fn a_file_opens_at_its_first_open_change_after_one_without_marks() {
    let fixture = files(&["a.txt"], &["c.txt"]);
    let other = text("c.txt", false).replace("c.txt 60\n", "new 60\n");
    std::fs::write(fixture.workspace().join("c.txt"), other).unwrap();
    let mut lapce = reading_a(fixture, DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    close_all(&mut lapce);
    turn_off(&mut lapce);
    open_changes(&mut lapce, "c.txt");
    wait_for_kind(&mut lapce, "c.txt", true);
    assert_eq!(seat(&lapce).line, 60);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    open(&mut lapce, "a.txt");
    assert_eq!(seat(&lapce).line, 150);
}

fn close_all(lapce: &mut Lapce) {
    close_focused_editor(lapce);
    lapce.settle();
}

/// None has a part that is alike in another, so that git takes none for one with another name.
fn write_picture(folder: &std::path::Path, name: &str, byte: u8) {
    std::fs::write(folder.join(name), [0xf0 + byte; 40]).unwrap();
}

/// One that has changed, a deleted one and a new one, between two files with lines. `r` goes to
/// each of them, and the next one marks it.
pub fn r_marks_a_file_without_text_as_a_whole() {
    let fixture = files(&["a.txt", "z.txt"], &[]);
    let folder = fixture.workspace();
    write_picture(&folder, "changed.png", 1);
    write_picture(&folder, "gone.png", 9);
    git_in(&folder, &["add", "changed.png", "gone.png"]);
    git_in(
        &folder,
        &["commit", "-qm", "pictures", "changed.png", "gone.png"],
    );
    write_picture(&folder, "changed.png", 2);
    std::fs::remove_file(folder.join("gone.png")).unwrap();
    write_picture(&folder, "new.png", 3);
    let mut lapce = reading_a(fixture, DiffView::Unified);
    let button = "Button \"Mark File as Reviewed\"";
    assert!(!sees(&mut lapce, button));
    press(&mut lapce, "r");
    press(&mut lapce, "r");
    for file in ["changed.png", "gone.png", "new.png"] {
        lapce.wait_until_app(file, move |lapce| {
            name(lapce) == file && is_open_without_text(lapce)
        });
        lapce.settle();
        let outline = lapce.snapshot();
        assert!(
            has_words(&outline, "This file has no text to compare."),
            "{file}"
        );
        assert!(sees(&mut lapce, button), "{file}");
        assert!(
            sees(&mut lapce, "CheckBox \"File, not reviewed\""),
            "{file}"
        );
        if file == "gone.png" {
            lapce.click_node(button);
        } else {
            press(&mut lapce, "r");
        }
        lapce.settle();
    }
    lapce.wait_until_app("the last file", |lapce| name(lapce) == "z.txt");
    known(&mut lapce);
    is_reviewed(&mut lapce, &[Open, Open]);
    press(&mut lapce, "u");
    lapce.click_node("ListBoxOption \"new.png\"");
    lapce.wait_until_app("it is open again", is_open_without_text);
    lapce.focus_editor();
    press(&mut lapce, "r");
    lapce.wait_until_app("the last file", |lapce| name(lapce) == "z.txt");
    known(&mut lapce);
    press(&mut lapce, "r");
    press(&mut lapce, "r");
    assert_eq!(note(&lapce).as_deref(), Some("All 5 files are reviewed."));
}

/// A file without text that is known to be not reviewed.
fn is_open_without_text(lapce: &Lapce) -> bool {
    read_first_tab(lapce, |tab| {
        Effect::untrack(|| {
            let diff = active_diff(tab);
            let files = tab.common.marking.files.get().unwrap();
            let name = diff.name_in_review();
            let reviewed = name.and_then(|name| files.reviewed(&name));
            assert!(!diff.shows_no_text() || diff.marks().is_none());
            diff.shows_no_text() && reviewed == Some(Open)
        })
    })
}

/// A file that only has another name, and an empty one. The note at the end is in the place of the
/// button.
pub fn r_marks_a_file_without_changed_lines_as_a_whole() {
    let fixture = files(&[], &["b.txt"]);
    let folder = fixture.workspace();
    git_in(&folder, &["mv", "b.txt", "c.txt"]);
    std::fs::write(folder.join("d_empty.txt"), "").unwrap();
    write_picture(&folder, "e.png", 1);
    let mut lapce = reading(fixture);
    // From the panel, with no file open.
    read_first_tab(&lapce, |tab| {
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    press(&mut lapce, "r");
    assert_eq!(lapce_focus(&lapce), Focus::Workbench);
    for file in ["c.txt", "d_empty.txt", "e.png"] {
        lapce.wait_until_app(file, move |lapce| name(lapce) == file);
        lapce.settle();
        assert_eq!(note(&lapce), None);
        press(&mut lapce, "r");
        lapce.settle();
    }
    let words = "All 3 files are reviewed.";
    lapce.wait_until_app(words, move |lapce| note(lapce).as_deref() == Some(words));
    assert!(!sees(&mut lapce, "Button \"Mark File as Reviewed\""));
    assert!(has_words(&lapce.snapshot(), words));
}

/// A repository within this one cannot be opened.
pub fn what_cannot_be_opened_is_named_at_the_end() {
    let fixture = files(&["a.txt"], &[]);
    let own = fixture.workspace().join("own");
    std::fs::create_dir(&own).unwrap();
    std::fs::write(own.join("text"), "text\n").unwrap();
    git_in(&own, &["init", "-q"]);
    git_in(&own, &["add", "."]);
    git_in(&own, &["commit", "-qm", "own"]);
    let mut lapce = reading_a(fixture, DiffView::Unified);
    press(&mut lapce, "r");
    press(&mut lapce, "r");
    let words = "All reviewed but own, which has no lines to show.";
    assert_eq!(note(&lapce).as_deref(), Some(words));
    assert_eq!(name(&lapce), "a.txt");
    lapce.click_node("Button \"Mark as Reviewed\"");
    lapce.wait_until_app("all is reviewed", |lapce| {
        note(lapce).as_deref() == Some("All 2 files are reviewed.")
    });
    assert!(!sees(&mut lapce, "Button \"Copy Comments"));
}

pub fn u_takes_nothing_back_on_another_branch() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    let folder = lapce.fixture.workspace().to_path_buf();
    let of_branch = |lapce: &Lapce| {
        read_first_tab(lapce, |tab| {
            let work = tab.review.work().flatten();
            format!("{:?}", work.unwrap().name)
        })
    };
    git_in(&folder, &["checkout", "-q", "-b", "other"]);
    lapce.wait_until_app("the other", |lapce| of_branch(lapce).contains("other"));
    wait_for_the_work(&mut lapce);
    known(&mut lapce);
    let before = reviewed(&lapce);
    press(&mut lapce, "u");
    assert_eq!(note(&lapce).as_deref(), Some("Nothing to undo."));
    assert_eq!(reviewed(&lapce), before);
    git_in(&folder, &["checkout", "-q", "main"]);
    lapce.wait_until_app("main", |lapce| of_branch(lapce).contains("main"));
    is_reviewed(&mut lapce, &[All, Open]);
}

/// Of a change that is reviewed in part each line is drawn as what it is.
pub fn each_line_shows_how_far_its_change_is_reviewed() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    let more = text("a.txt", true).replace("a.txt new 20\n", "a.txt new 20\nmore\n");
    write(&mut lapce, "a.txt", more);
    is_reviewed(&mut lapce, &[Part, Open]);
    let marks = read_first_tab(&lapce, |tab| {
        Effect::untrack(|| {
            let marks = active_diff(tab).marks().unwrap();
            [
                (Left, 19),
                (Right, 19),
                (Right, 20),
                (Left, 149),
                (Right, 150),
            ]
            .map(|(side, line)| marks.of_line(side, line))
        })
    });
    let (done, part) = (LineMark::Reviewed, LineMark::OpenInPart);
    assert_eq!(marks, [done, done, part, LineMark::Open, LineMark::Open]);
}

pub fn a_file_that_nobody_has_marked_has_no_box_with_review_off() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    assert!(sees(&mut lapce, "CheckBox \"File, not reviewed\""));
    turn_off(&mut lapce);
    assert!(!sees(&mut lapce, "CheckBox \"File,"));
}

/// Another program writes one of the two before the list is told of it.
pub fn what_changed_before_it_was_marked_with_others_is_left() {
    let fixture = files(&["a.txt"], &[]);
    let folder = fixture.workspace().to_path_buf();
    write_picture(&folder, "one.png", 1);
    write_picture(&folder, "two.png", 2);
    let mut lapce = reading_a(fixture, DiffView::Unified);
    lapce.click_node("CheckBox \"File, not reviewed\"");
    is_reviewed(&mut lapce, &[All, All]);
    with_first_tab(&mut lapce, move |tab| {
        write_picture(&folder, "two.png", 3);
        let names = ["one.png", "two.png"].map(str::to_string);
        tab.review.mark_files(&names);
    });
    lapce.wait_until_app("the one that is left", |lapce| name(lapce) == "two.png");
    lapce.settle();
    assert_eq!(note(&lapce), None);
    wait_in_the_list(&mut lapce, &[("one.png", All), ("two.png", Open)]);
}

const RUST: &str = "\
fn one() {
    1
}

fn two() {
    2
}

const C: u8 = 1;

fn three() {
    3
}
";

/// Shift+R in a function with a change, one without, and in none.
pub fn shift_r_marks_the_changes_of_a_function() {
    let new = RUST.replace("    2\n", "    20\n    let a = 1;\n");
    let new = new.replace("u8 = 1", "u8 = 2");
    let fixture = Fixture::new()
        .file("a.rs", RUST)
        .git("main", &[("a.rs", &new)]);
    let mut lapce = reading(fixture);
    show_as(&mut lapce, DiffView::Unified);
    open(&mut lapce, "a.rs");
    make_tree(&mut lapce, Left);
    make_tree(&mut lapce, Right);
    known(&mut lapce);
    put_caret_on(&mut lapce, Right, 13, 0);
    shift_r(&mut lapce);
    assert_eq!(
        note(&lapce).as_deref(),
        Some("Nothing has changed in three.")
    );
    assert!(sees(&mut lapce, "Button \"Next Change"));
    put_caret_on(&mut lapce, Right, 1, 0);
    shift_r(&mut lapce);
    assert_eq!(note(&lapce).as_deref(), Some("Nothing has changed in one."));
    put_caret_on(&mut lapce, Right, 10, 0);
    shift_r(&mut lapce);
    assert_eq!(note(&lapce).as_deref(), Some("No function here."));
    assert!(sees(&mut lapce, "Button \"Mark Change"));
    is_reviewed(&mut lapce, &[Open, Open]);
    put_caret_on(&mut lapce, Right, 5, 0);
    shift_r(&mut lapce);
    is_reviewed(&mut lapce, &[All, Open]);
    assert_eq!(seat(&lapce).line, 9, "the next change");
}

pub fn shift_r_stays_in_a_file_until_it_is_done() {
    let new = RUST.replace("    1\n", "    10\n");
    let new = new.replace("    2\n", "    20\n");
    let fixture = Fixture::new()
        .file("a.rs", RUST)
        .file("b.rs", RUST)
        .git("main", &[("a.rs", &new), ("b.rs", &new)]);
    let mut lapce = reading(fixture);
    show_as(&mut lapce, DiffView::Unified);
    open(&mut lapce, "a.rs");
    make_tree(&mut lapce, Left);
    make_tree(&mut lapce, Right);
    known(&mut lapce);
    put_caret_on(&mut lapce, Right, 5, 0);
    shift_r(&mut lapce);
    is_reviewed(&mut lapce, &[Open, All]);
    assert_eq!((name(&lapce).as_str(), seat(&lapce).line), ("a.rs", 2));
    assert_eq!(
        note(&lapce).as_deref(),
        Some("1 change in this file not reviewed.")
    );
}

/// They stand above the function, in what is before it.
pub fn shift_r_leaves_what_was_removed_above_the_function() {
    let old = RUST.replace("fn two", "// of two\nfn two");
    let new = RUST.replace("    2\n", "    20\n");
    let fixture = Fixture::new()
        .file("a.rs", &old)
        .git("main", &[("a.rs", &new)]);
    let mut lapce = reading(fixture);
    show_as(&mut lapce, DiffView::Unified);
    open(&mut lapce, "a.rs");
    make_tree(&mut lapce, Left);
    make_tree(&mut lapce, Right);
    known(&mut lapce);
    put_caret_on(&mut lapce, Right, 5, 0);
    shift_r(&mut lapce);
    is_reviewed(&mut lapce, &[Open, All]);
}

fn shift_r(lapce: &mut Lapce) {
    lapce.press_key("R", &["shift"]);
    lapce.settle();
}

/// What the menu of a line says of marks.
pub fn the_menu_of_a_line_marks_too() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    put_caret_on(&mut lapce, Right, 20, 0);
    let (x, y) = point_of(&lapce, 20);
    lapce.click_at_with("secondary", x, y);
    lapce.settle();
    let items = lapce.with_headless(|lapce| {
        let window = lapce.app.windows()[0];
        let menu = lapce.app.context_menu(window).expect("a menu");
        let items = menu.items();
        let items = items.iter().map(|item| match item {
            MenuItemKind::MenuItem(item) => item.text(),
            _ => String::new(),
        });
        items.collect::<Vec<_>>()
    });
    assert_eq!(
        items[..3],
        [
            "Comment",
            "Mark Change as Not Reviewed",
            "Mark File as Reviewed"
        ],
        "{items:?}"
    );
}

/// The box of a comment takes rows between the lines of the change.
pub fn a_comment_within_a_change_leaves_its_lines_to_be_seen() {
    let alike = numbered("alike", 30);
    let new = format!("{alike}{}{alike}", numbered("high", 30));
    let fixture = Fixture::new()
        .file("a.txt", &format!("{alike}{alike}"))
        .git("main", &[("a.txt", &new)]);
    let mut lapce = reading_a(fixture, DiffView::Unified);
    let mut seen = in_sight(&lapce);
    put_caret_on(&mut lapce, Right, 35, 0);
    seen.extend(in_sight(&lapce));
    press(&mut lapce, "c");
    for line in 0..12 {
        lapce.type_text(&format!("line {line}"));
        lapce.press_key("Enter", &["shift"]);
        lapce.settle();
        seen.extend(in_sight(&lapce));
    }
    lapce.type_text("r");
    press(&mut lapce, "Escape");
    assert_eq!(reviewed(&lapce), [Open], "the letter was typed");
    put_caret_on(&mut lapce, Right, 31, 0);
    seen.extend(in_sight(&lapce));
    let mut steps = 0;
    while reviewed(&lapce) == [Open] {
        press(&mut lapce, "r");
        assert!(marked(&lapce).is_subset(&seen), "{steps}");
        seen.extend(in_sight(&lapce));
        steps += 1;
        assert!(steps < 5);
    }
    assert!(steps > 1, "it is higher than the view with the box");
}

/// A row at the edge of the view is not in sight by a part of it.
pub fn a_line_is_seen_once_all_of_its_row_is_in_view() {
    let line = |n: usize, is_new: bool| match n {
        100 | 101 | 200 | 201 if is_new => format!("new {n}\n"),
        _ => format!("line {n}\n"),
    };
    let [old, new] =
        [false, true].map(|is| (1..=300).map(|n| line(n, is)).collect::<String>());
    let fixture = Fixture::new()
        .file("a.txt", &old)
        .git("main", &[("a.txt", &new)]);
    let mut lapce = reading(fixture);
    show_as(&mut lapce, DiffView::FullFile);
    go_to(&mut lapce, "a.txt", Some(1), true);
    known(&mut lapce);
    let unseen = |lapce: &Lapce, n: usize| {
        read_first_tab(lapce, move |tab| {
            let diff = active_diff(tab);
            let marks = Effect::untrack(|| diff.marks()).unwrap();
            let changes = Effect::untrack(|| marks.changes());
            let of = diff.first_unseen(&marks, &changes.all()[n]);
            of.map(|(side, line, _)| (side, line + 1))
        })
    };
    // How far the first line of a change is from the top of the view.
    let scroll = |lapce: &mut Lapce, side: Side, line: usize, rows: f64| {
        with_first_tab(lapce, move |tab| {
            let editor = active(tab);
            let at = editor.doc().both().unwrap().table.line_of(side, line - 1);
            let row = editor.drawn_row(RVLine::new(at.unwrap(), 0)).unwrap();
            let y = (row as f64 - rows) * line_height(&editor);
            editor.scroll_to().set(Some(Vec2::new(0.0, y)));
        });
    };
    let (_, height) = view_of(&lapce);
    let rows = height / read_first_tab(&lapce, |tab| line_height(&active(tab)));
    assert_eq!(unseen(&lapce, 0), Some((Left, 100)));
    scroll(&mut lapce, Right, 101, rows - 0.5);
    assert_eq!(unseen(&lapce, 0), Some((Right, 101)));
    scroll(&mut lapce, Right, 101, rows - 1.0);
    assert_eq!(unseen(&lapce, 0), None);
    scroll(&mut lapce, Left, 200, -0.5);
    assert_eq!(unseen(&lapce, 1), Some((Left, 200)));
    scroll(&mut lapce, Left, 200, 0.0);
    assert_eq!(unseen(&lapce, 1), None);
}

/// The second file takes the tab of the first one.
pub fn a_box_is_of_the_file_that_its_tab_shows_now() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    let tabs = |lapce: &Lapce| kinds(lapce).len();
    assert_eq!(tabs(&lapce), 1);
    open(&mut lapce, "b.txt");
    assert_eq!(tabs(&lapce), 1);
    lapce.click_node("CheckBox \"Change, line 20, not reviewed\"");
    is_reviewed(&mut lapce, &[All, Open]);
    lapce.click_node("CheckBox \"File, reviewed in part\"");
    is_reviewed(&mut lapce, &[All, All]);
    open(&mut lapce, "a.txt");
    is_reviewed(&mut lapce, &[Open, Open]);
}

/// Undo is the box's own while that is written in.
pub fn undo_in_a_box_takes_back_no_mark() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    press(&mut lapce, "c");
    lapce.type_text("one");
    lapce.settle();
    assert_eq!(texts(&lapce), ["one"]);
    lapce.press_command_key("z", &[]);
    lapce.settle();
    assert_ne!(texts(&lapce), ["one"]);
    is_reviewed(&mut lapce, &[All, Open]);
}

/// Opens a file of the list and runs `then`, before anything of the file is known.
fn open_and(
    lapce: &mut Lapce,
    name: &'static str,
    then: impl Fn(&WindowTabData) + Send + 'static,
) {
    with_first_tab(lapce, move |tab| {
        let Some(Ok(review)) = Effect::untrack(|| tab.review.review()) else {
            panic!("no review");
        };
        let files = &review.files;
        let file = files.iter().find(|file| file.diff.path().ends_with(name));
        tab.review.open(file.unwrap());
        then(tab);
    });
    wait_for_kind(lapce, name, true);
    known(lapce);
}

/// As a key that is held presses it.
pub fn r_waits_for_the_marks_of_a_file_that_has_just_opened() {
    let mut lapce =
        reading_a(files(&["a.txt", "b.txt", "c.txt"], &[]), DiffView::Unified);
    open_and(&mut lapce, "b.txt", |tab| {
        for _ in 0..5 {
            tab.review.mark_change();
        }
    });
    is_reviewed(&mut lapce, &[All, Open]);
    assert_eq!(seat(&lapce).line, 150);
    assert_eq!(note(&lapce), None);
    open_and(&mut lapce, "c.txt", |tab| {
        tab.review.go_to_next_open_change()
    });
    assert_eq!((name(&lapce).as_str(), seat(&lapce).line), ("c.txt", 150));
    is_reviewed(&mut lapce, &[Open, Open]);
    // It is not for another file, nor for the same one later.
    open_and(&mut lapce, "a.txt", |tab| {
        tab.review.mark_change();
        let Some(Ok(review)) = Effect::untrack(|| tab.review.review()) else {
            panic!("no review");
        };
        tab.review.open(&review.files[2]);
        tab.review.open(&review.files[0]);
    });
    is_reviewed(&mut lapce, &[Open, Open]);
    open(&mut lapce, "c.txt");
    is_reviewed(&mut lapce, &[Open, Open]);
}

/// Neither is what git or a reader of lines takes for a text of lines, and both are shown as one.
pub fn a_text_with_a_nul_or_with_old_line_ends_is_reviewed_by_its_lines() {
    let cr = |second: &str| format!("a\r{second}\rc\r");
    let nul = |last: &str| format!("one\n\0\n{last}\n");
    let fixture = Fixture::new()
        .file("a_nul.txt", &nul("a"))
        .file("b_cr.txt", &cr("b"))
        .file("c.txt", "one\n")
        .git(
            "main",
            &[
                ("a_nul.txt", &nul("b")),
                ("b_cr.txt", &cr("x")),
                ("c.txt", "two\n"),
            ],
        );
    let mut lapce = reading(fixture);
    open(&mut lapce, "a_nul.txt");
    for name_now in ["a_nul.txt", "b_cr.txt", "c.txt"] {
        assert_eq!(name(&lapce), name_now);
        known(&mut lapce);
        is_reviewed(&mut lapce, &[Open]);
        press(&mut lapce, "r");
    }
    assert_eq!(note(&lapce).as_deref(), Some("All 3 files are reviewed."));
    let all = [("a_nul.txt", All), ("b_cr.txt", All), ("c.txt", All)];
    wait_in_the_list(&mut lapce, &all);
    let count = read_first_tab(&lapce, |tab| {
        let files = tab.common.marking.files.get_untracked().unwrap();
        Effect::untrack(|| files.all()).map(|all| (all.files, all.reviewed))
    });
    assert_eq!(count, Some((3, 3)));
    close_all(&mut lapce);
    wait_in_the_list(&mut lapce, &all);
}

/// The list works its marks out on another thread, which `settle` does not know of.
#[track_caller]
fn wait_in_the_list(lapce: &mut Lapce, wanted: &[(&'static str, Reviewed)]) {
    let at = std::panic::Location::caller().line();
    let of = wanted.to_vec();
    lapce.wait_until_app(&format!("line {at}: {wanted:?}"), move |lapce| {
        of.iter()
            .all(|(name, state)| in_the_list(lapce, name) == Some(*state))
    });
}

fn in_the_list(lapce: &Lapce, name: &'static str) -> Option<Reviewed> {
    read_first_tab(lapce, move |tab| {
        let files = tab.common.marking.files.get_untracked().unwrap();
        Effect::untrack(|| files.reviewed(name))
    })
}

/// The list takes two files as not reviewed, which are larger than what it reads, and their
/// differences show nothing that is left.
pub fn r_goes_through_each_file_once_and_tells_what_is_left() {
    let large = |fifth: &str, last: &str| {
        // The long lines are among the hidden ones.
        let many = format!("{}\n", "large ".repeat(1200)).repeat(300);
        let few = numbered("few", 9);
        format!("{few}{fifth}\n{few}{many}{few}{last}\n")
    };
    let (old, new) = (large("5", "end"), large("five", "the end"));
    let names = ["a_large.txt", "b_large.txt"];
    let mut fixture = Fixture::new().file("c.txt", "one\n");
    for name in names {
        fixture = fixture.file(name, &old);
    }
    let fixture = fixture.git(
        "main",
        &[(names[0], &new), (names[1], &new), ("c.txt", "two\n")],
    );
    let mut lapce = reading(fixture);
    for name in names {
        open(&mut lapce, name);
        read_first_tab(&lapce, |tab| tab.main_split.turn_file(Whole::Mark));
        is_reviewed(&mut lapce, &[All, All]);
        write(&mut lapce, name, large("five", "end"));
        is_reviewed(&mut lapce, &[All]);
    }
    open(&mut lapce, "c.txt");
    lapce.wait_until_app("what the list takes them for", move |lapce| {
        names.map(|name| in_the_list(lapce, name)) == [Some(Open); 2]
    });
    press(&mut lapce, "r");
    lapce.wait_until_app("the note", |lapce| note(lapce).is_some());
    lapce.settle();
    assert_eq!(
        note(&lapce).as_deref(),
        Some(
            "All reviewed but a_large.txt and 1 more, which have no lines to show."
        )
    );
}

/// The key comes before the list is told of another picture.
pub fn a_picture_that_is_written_since_is_not_told_as_reviewed() {
    let fixture = Fixture::new().file("a.txt", "one\n").git("main", &[]);
    let folder = fixture.workspace().to_path_buf();
    write_picture(&folder, "new.png", 1);
    let mut lapce = reading(fixture);
    open_from_the_list(&mut lapce, "new.png");
    lapce.wait_until_app("the picture", is_open_without_text);
    lapce.settle();
    with_first_tab(&mut lapce, move |tab| {
        write_picture(&folder, "new.png", 2);
        tab.review.mark_change();
    });
    lapce.settle();
    assert_eq!(note(&lapce), None);
    assert_eq!(in_the_list(&lapce, "new.png"), Some(Open));
    let words = "The file is reviewed.";
    lapce.wait_until_app(words, move |lapce| {
        read_first_tab(lapce, |tab| tab.review.mark_change());
        note(lapce).as_deref() == Some(words)
    });
    wait_in_the_list(&mut lapce, &[("new.png", All)]);
}

pub fn u_goes_on_from_a_mark_that_is_there_no_more() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, All]);
    // As another window does.
    read_first_tab(&lapce, |tab| {
        let marks = Effect::untrack(|| active_diff(tab).marks()).unwrap();
        let lines = [149..150, 149..150].map(Lines::from);
        marks.act(lines, Whole::TakeOff, |_| {});
    });
    is_reviewed(&mut lapce, &[All, Open]);
    press(&mut lapce, "u");
    is_reviewed(&mut lapce, &[Open, Open]);
    press(&mut lapce, "u");
    let words = "Nothing to undo.";
    lapce.wait_until_app(words, move |lapce| note(lapce).as_deref() == Some(words));
}

/// Its text is as it was in the base, so it is no file of the list.
pub fn u_tells_of_a_mark_in_a_file_that_has_left_the_list() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    open(&mut lapce, "b.txt");
    let path = path_of(&lapce, "a.txt");
    std::fs::write(path, text("a.txt", false)).unwrap();
    lapce.wait_for("it has left", |o| !o.contains("ListBoxOption \"a.txt\""));
    press(&mut lapce, "u");
    let words = "Undone in a.txt, which is not in the list now.";
    lapce.wait_until_app(words, move |lapce| note(lapce).as_deref() == Some(words));
    assert_eq!(name(&lapce), "b.txt");
}

/// With and without comments, whose list is over that of the files.
pub fn u_in_the_list_tells_of_a_file_that_has_left_it() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    let words = "Undone in a.txt, which is not in the list now.";
    let list = "ListBox \"Changed files\"";
    let path = path_of(&lapce, "a.txt");
    let changed = std::fs::read_to_string(&path).unwrap();
    for has_comments in [false, true] {
        open(&mut lapce, "a.txt");
        press(&mut lapce, "r");
        is_reviewed(&mut lapce, &[All, Open]);
        open(&mut lapce, "b.txt");
        if has_comments {
            crate::comment_list::write(&mut lapce, Side::Right, 20, "on b");
        }
        std::fs::write(&path, text("a.txt", false)).unwrap();
        lapce.wait_for("it has left", |o| !o.contains("ListBoxOption \"a.txt\""));
        read_first_tab(&lapce, |tab| {
            tab.common.focus.set(Focus::Panel(PanelKind::Review));
        });
        lapce.wait_for("the list has the keys", |o| {
            has_node(o, &format!("{list} focused"))
        });
        press(&mut lapce, "u");
        let o = lapce.wait_for(words, |o| has_words(o, words));
        let of = |node: &str| bounds(find_node(&o, node).unwrap()).unwrap();
        let (_, top, _, height) = of(&format!("Label value=\"{words}\""));
        let under = of(list).1;
        assert!((under - top - height).abs() < 1.0, "{o}");
        press(&mut lapce, "ArrowDown");
        lapce.wait_for("a key takes it away", |o| !has_words(o, words));
        std::fs::write(&path, &changed).unwrap();
        lapce.wait_for("it is back", |o| o.contains("ListBoxOption \"a.txt\""));
    }
}

pub fn r_from_the_panel_opens_a_file_and_goes_into_it() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    for has_settings in [false, true] {
        close_all(&mut lapce);
        if has_settings {
            send(&mut lapce, LapceWorkbenchCommand::OpenSettings);
            lapce.settle();
        }
        read_first_tab(&lapce, |tab| {
            tab.panel.show_panel(&PanelKind::Review);
            tab.common.focus.set(Focus::Panel(PanelKind::Review));
        });
        lapce.settle();
        press(&mut lapce, "r");
        wait_for_kind(&mut lapce, "a.txt", true);
        lapce.settle();
        assert_eq!(
            lapce_focus(&lapce),
            Focus::Workbench,
            "settings {has_settings}"
        );
        assert!(reviewed(&lapce).iter().all(|of| *of == Open));
    }
}

pub fn r_does_nothing_from_the_panel_with_review_off() {
    let mut lapce = reading_a(files(&["a.txt"], &[]), DiffView::Unified);
    turn_off(&mut lapce);
    let the_list = Focus::Panel(PanelKind::Review);
    read_first_tab(&lapce, |tab| {
        tab.panel.show_panel(&PanelKind::Review);
        tab.common.focus.set(Focus::Panel(PanelKind::Review));
    });
    lapce.settle();
    for key in ["r", "R"] {
        match key {
            "r" => press(&mut lapce, "r"),
            _ => shift_r(&mut lapce),
        }
        assert_eq!(lapce_focus(&lapce), the_list, "{key}");
        assert_eq!(note(&lapce), None, "{key}");
    }
}

/// Through all of the file first, and then through the others in the order of the list, after the
/// last from the first.
pub fn r_stays_in_a_file_until_it_is_done() {
    let fixture = files(&["a.txt", "b.txt", "c.txt"], &[]);
    let mut lapce = reading(fixture);
    show_as(&mut lapce, DiffView::Unified);
    open(&mut lapce, "b.txt");
    put_caret_on(&mut lapce, Right, 150, 0);
    known(&mut lapce);
    let mut steps = Vec::new();
    while note(&lapce).as_deref() != Some("All 3 files are reviewed.") {
        steps.push((name(&lapce), seat(&lapce).line, note(&lapce)));
        assert!(steps.len() < 9, "{steps:?}");
        press(&mut lapce, "r");
        known(&mut lapce);
    }
    let wanted = [
        ("b.txt", 150, None),
        ("b.txt", 20, Some("1 change in this file not reviewed.")),
        ("c.txt", 20, None),
        ("c.txt", 150, None),
        ("a.txt", 20, None),
        ("a.txt", 150, None),
    ];
    let wanted = wanted.map(|(name, line, note)| {
        (name.to_string(), line, note.map(str::to_string))
    });
    assert_eq!(steps, wanted);
}

/// From a change that is reviewed too, and from where there is none: that only moves.
pub fn r_goes_back_to_a_change_before_the_caret() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    let told = |count: &str| Some(format!("{count} in this file not reviewed."));
    put_caret_on(&mut lapce, Right, 190, 0);
    press(&mut lapce, "r");
    assert_eq!((name(&lapce).as_str(), seat(&lapce).line), ("a.txt", 20));
    assert_eq!(note(&lapce), told("2 changes"));
    is_reviewed(&mut lapce, &[Open, Open]);

    put_caret_on(&mut lapce, Right, 150, 0);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[Open, All]);
    assert_eq!((name(&lapce).as_str(), seat(&lapce).line), ("a.txt", 20));
    assert_eq!(note(&lapce), told("1 change"));

    put_caret_on(&mut lapce, Right, 150, 0);
    press(&mut lapce, "r");
    assert_eq!((name(&lapce).as_str(), seat(&lapce).line), ("a.txt", 20));
    assert_eq!(note(&lapce), told("1 change"));
}

/// Its press would lead round in the file otherwise, and never to another one.
pub fn the_next_open_change_is_in_another_file_after_the_last_one() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::Unified);
    put_caret_on(&mut lapce, Right, 150, 0);
    send(&mut lapce, LapceWorkbenchCommand::NextOpenChange);
    wait_for_kind(&mut lapce, "b.txt", true);
    known(&mut lapce);
    assert_eq!((name(&lapce).as_str(), seat(&lapce).line), ("b.txt", 20));
    assert_eq!(note(&lapce), None);
}

/// The other file comes before the mark is made.
pub fn r_does_not_go_on_from_a_file_that_was_left() {
    let mut lapce =
        reading_a(files(&["a.txt", "b.txt", "c.txt"], &[]), DiffView::Unified);
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    with_first_tab(&mut lapce, |tab| {
        tab.review.mark_change();
        let Some(Ok(review)) = Effect::untrack(|| tab.review.review()) else {
            panic!("no review");
        };
        tab.review.open(&review.files[2]);
    });
    wait_for_kind(&mut lapce, "c.txt", true);
    lapce.wait_until_app("the mark", |lapce| {
        in_the_list(lapce, "a.txt") == Some(All)
    });
    lapce.settle();
    assert_eq!((name(&lapce).as_str(), seat(&lapce).line), ("c.txt", 20));
}

/// Whether a line is wholly in view, side by side.
fn view_has(lapce: &Lapce, side: Side, line: usize) -> bool {
    read_first_tab(lapce, move |tab| {
        let diff = active_diff(tab);
        let editor = if side == Left {
            &diff.left
        } else {
            &diff.right
        };
        let view = editor.viewport().get_untracked();
        let height = line_height(editor);
        let row = editor.drawn_row(RVLine::new(line - 1, 0));
        row.is_some_and(|row| {
            let top = row as f64 * height;
            top > view.y0 - 1.5 && top + height < view.y1 + 1.5
        })
    })
}

/// Not where both compare with the same text either.
pub fn a_difference_of_source_control_has_no_marks_of_the_same_base() {
    let mut lapce = reading(files(&["a.txt"], &[]));
    turn_off(&mut lapce);
    with_first_tab(&mut lapce, |tab| {
        let Some(Ok(review)) = Effect::untrack(|| tab.review.review()) else {
            panic!("no review");
        };
        let path = tab.workspace.path.as_ref().unwrap().join("a.txt");
        tab.common
            .internal_command
            .send(InternalCommand::OpenFileChanges {
                old: path.clone(),
                version: review.commit.clone().unwrap(),
                path,
                is_left_out: false,
            });
    });
    wait_for_kind(&mut lapce, "a.txt", true);
    lapce.settle();
    let has_marks = read_first_tab(&lapce, |tab| {
        Effect::untrack(|| active_diff(tab).marks().is_some())
    });
    assert!(!has_marks);
    press(&mut lapce, "r");
    assert_eq!(in_the_list(&lapce, "a.txt"), Some(Open));
}

/// Whether a line of the new side was in sight.
fn was_seen(lapce: &Lapce, line: usize) -> bool {
    read_first_tab(lapce, move |tab| {
        let marks = Effect::untrack(|| active_diff(tab).marks()).unwrap();
        let line = line - 1..line;
        marks.with_seen(|seen| seen.first_unseen(&[0..0, line])[1].is_none())
    })
}

pub fn what_a_view_goes_past_was_not_in_sight() {
    let mut lapce = reading(files(&["a.txt"], &[]));
    show_as(&mut lapce, DiffView::FullFile);
    open_and(&mut lapce, "a.txt", |tab| {
        active_diff(tab).go_to_line(Right, 149);
    });
    assert_eq!(seat(&lapce).line, 150);
    assert!(was_seen(&lapce, 150));
    assert!(!was_seen(&lapce, 20));
}

fn high_change() -> Fixture {
    let alike = numbered("alike", 40);
    let high = format!("{alike}{}{alike}", numbered("high", 100));
    Fixture::new()
        .file("a.txt", &format!("{alike}{alike}"))
        .git("main", &[("a.txt", &high)])
}

/// The lines around the caret are shown first, which moves all below them down.
pub fn what_moves_on_the_way_to_the_caret_was_not_in_sight() {
    let mut lapce = reading_a(high_change(), DiffView::SideBySide);
    let mut shown = in_sight(&lapce);
    for line in [120, 1] {
        put_caret(&mut lapce, Right, line, 0);
        shown.extend(in_sight(&lapce));
        for line in 41..=140 {
            let was_shown = shown.contains(&("a.txt".to_string(), Right, line - 1));
            assert_eq!(was_seen(&lapce, line), was_shown, "line {line}");
        }
    }
}

pub fn what_the_caret_goes_through_with_a_key_held_was_in_sight() {
    let mut lapce = reading_a(high_change(), DiffView::SideBySide);
    put_caret(&mut lapce, Right, 41, 0);
    for _ in 41..140 {
        lapce.press_key("ArrowDown", &[]);
    }
    lapce.settle();
    assert_eq!(seat(&lapce).line, 140);
    for line in 41..=140 {
        assert!(was_seen(&lapce, line), "line {line}");
    }
}

/// As one comes back from the first change of the file after it.
pub fn what_is_above_the_last_change_was_not_in_sight() {
    let mut lapce = reading(files(&["a.txt"], &[]));
    show_as(&mut lapce, DiffView::FullFile);
    open_and(&mut lapce, "a.txt", |tab| {
        active_diff(tab).start_at(Step::Previous);
    });
    assert_eq!(seat(&lapce).line, 150);
    assert!(was_seen(&lapce, 150) && !was_seen(&lapce, 20));
}

pub fn what_is_read_with_review_off_was_not_in_sight() {
    let alike = numbered("alike", 30);
    let high = format!("{alike}{}{alike}", numbered("high", 100));
    let high = high.replacen("alike 0\n", "first\n", 1);
    let fixture = Fixture::new()
        .file("a.txt", &format!("{alike}{alike}"))
        .git("main", &[("a.txt", &high)]);
    let mut lapce = reading_a(fixture, DiffView::SideBySide);
    // With a mark the changes are known while review is off.
    press(&mut lapce, "r");
    is_reviewed(&mut lapce, &[All, Open]);
    assert!(was_seen(&lapce, 31) && !was_seen(&lapce, 130));
    lapce.focus_editor();
    turn_off(&mut lapce);
    put_caret(&mut lapce, Right, 130, 0);
    let (top, _) = view_of(&lapce);
    put_caret(&mut lapce, Right, 31, 0);
    assert!(view_of(&lapce).0 < top);
    turn_on(&mut lapce);
    wait_for_the_answer(&mut lapce);
    known(&mut lapce);
    assert!(was_seen(&lapce, 31) && !was_seen(&lapce, 130));
}

pub fn what_a_tab_shows_behind_another_was_not_in_sight() {
    let mut lapce = reading_a(files(&["a.txt", "b.txt"], &[]), DiffView::FullFile);
    assert!(was_seen(&lapce, 20));
    let id = read_first_tab(&lapce, |tab| active_diff(tab).id);
    go_to(&mut lapce, "b.txt", Some(1), true);
    wait_for_kind(&mut lapce, "b.txt", true);
    known(&mut lapce);
    let behind = move |tab: &WindowTabData| {
        let diffs = tab.main_split.diff_editors;
        diffs.with_untracked(|diffs| diffs[&id].clone())
    };
    // In the place of a line that was in sight.
    let newer = text("a.txt", true).replace("a.txt new 20", "newer");
    std::fs::write(path_of(&lapce, "a.txt"), &newer).unwrap();
    lapce.wait_until_app("the new text", move |lapce| {
        let newer = newer.clone();
        read_first_tab(lapce, move |tab| {
            let diff = behind(tab);
            let is_compared = Effect::untrack(|| {
                diff.marks().is_some_and(|marks| marks.is_known())
            });
            is_compared && diff.right.text().to_string() == newer
        })
    });
    lapce.settle();
    let is_seen = |line: usize| {
        read_first_tab(&lapce, move |tab| {
            let marks = Effect::untrack(|| behind(tab).marks()).unwrap();
            let lines = [0..0, line - 1..line];
            marks.with_seen(|seen| seen.first_unseen(&lines)[1].is_none())
        })
    };
    assert!(!is_seen(20));
}

pub fn nothing_is_marked_by_a_key_with_review_off() {
    let fixture = files(&["a.txt"], &[]);
    write_picture(&fixture.workspace(), "new.png", 1);
    let mut lapce = reading_a(fixture, DiffView::SideBySide);
    lapce.focus_editor();
    turn_off(&mut lapce);
    for command in [
        LapceWorkbenchCommand::MarkChange,
        LapceWorkbenchCommand::MarkFunction,
        LapceWorkbenchCommand::MarkFile,
    ] {
        press(&mut lapce, "Escape");
        assert_eq!(note(&lapce), None);
        send(&mut lapce, command);
        lapce.settle();
        let words = "Changes are marked while Review is on.";
        assert_eq!(note(&lapce).as_deref(), Some(words));
        assert_eq!(in_the_list(&lapce, "a.txt"), Some(Open));
    }
    open_from_the_list(&mut lapce, "new.png");
    lapce.wait_until_app("the picture", is_open_without_text);
    lapce.settle();
    assert!(!sees(&mut lapce, "Button \"Mark File as Reviewed\""));
}
