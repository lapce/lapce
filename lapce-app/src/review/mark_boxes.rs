//! The boxes that show how far a change and a file are reviewed, and mark them.

use std::{rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView, ParentView,
    accesskit::{Role, Toggled},
    event::{Event, listener},
    reactive::{Effect, Memo, ReadSignal, RwSignal, SignalGet, SignalWith},
    style::{CursorStyle, Style},
    views::{Decorators, Empty, Label, Stack, Svg},
};

use super::{
    ReviewData,
    diff_marks::{DiffMarks, lines_of},
    mark::{Lines, Reviewed},
    reviewed::Whole,
};
use crate::{
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    editor::{
        EditorData,
        changes::{self, Change},
        diff::DiffEditorData,
        diff_rows::Side,
    },
    focus_target::navigable,
    keyed_stack::keyed_stack,
    settings::checkbox_of_a_part,
};

fn toggled(reviewed: Reviewed) -> Toggled {
    match reviewed {
        Reviewed::None => Toggled::False,
        Reviewed::Part => Toggled::Mixed,
        Reviewed::All => Toggled::True,
    }
}

pub const fn words(reviewed: Reviewed) -> &'static str {
    match reviewed {
        Reviewed::None => "not reviewed",
        Reviewed::Part => "reviewed in part",
        Reviewed::All => "reviewed",
    }
}

/// What a press makes of it.
pub const fn turned(reviewed: Reviewed) -> Whole {
    match reviewed {
        Reviewed::All => Whole::TakeOff,
        Reviewed::None | Reviewed::Part => Whole::Mark,
    }
}

/// "Change, lines 16 to 24, reviewed in part".
fn name_of(change: &Change, reviewed: Reviewed) -> String {
    let side = changes::side_of(&change.lines);
    let lines = &change.lines[side as usize];
    let word = match (side, lines.len()) {
        (Side::Left, 1) => "removed line",
        (Side::Left, _) => "removed lines",
        (Side::Right, 1) => "line",
        (Side::Right, _) => "lines",
    };
    let numbers = match lines.len() {
        1 => format!("{}", lines.end),
        _ => format!("{} to {}", lines.start + 1, lines.end),
    };
    format!("Change, {word} {numbers}, {}", words(reviewed))
}

/// The boxes at the first lines of the changes in the gutter of an editor. One whose first line is
/// above the view stands at the first one in sight.
pub struct ChangeBoxes {
    editor: EditorData,
    gutter_width: Memo<f64>,
    icon_padding: f32,
}

/// A box in view: the number of its change, and its top in the view.
type Placed = (usize, f64);

impl ChangeBoxes {
    pub fn new(
        editor: EditorData,
        gutter_width: Memo<f64>,
        icon_padding: f32,
    ) -> Self {
        Self {
            editor,
            gutter_width,
            icon_padding,
        }
    }

    fn placed(&self) -> Memo<Vec<Placed>> {
        let editor = self.editor.clone();
        Memo::new(move |_| {
            let Some(marks) = editor.diff_marks() else {
                return Vec::new();
            };
            let (changes, reviewed) = (marks.changes(), marks.reviewed());
            editor.track_diff_rows();
            let height = editor.common.config.get().editor.line_height() as f64;
            let view = editor.viewport().get();
            let own_side = match editor.doc_signal().get().both() {
                Some(_) => None,
                None => editor.diff_rows().map(|(_, side)| side),
            };
            let is_reviewing = editor.common.is_reviewing();
            let all = changes.all();
            let rows = |change: &Change| editor.rows_of_change(change);
            let first = all.partition_point(|change| {
                rows(change).is_none_or(|rows| rows.end as f64 * height <= view.y0)
            });
            let mut placed = Vec::new();
            for (n, change) in all.iter().enumerate().skip(first) {
                // Beside each other the new side has the one of both.
                let side = changes::side_of(&change.lines);
                let is_own = own_side.is_none_or(|own| own == side);
                let Some(all_rows) = rows(change) else {
                    continue;
                };
                if all_rows.start as f64 * height >= view.y1 {
                    break;
                }
                let own_rows = match own_side {
                    Some(_) if is_own => {
                        let mut own = change.clone();
                        own.lines[side.other() as usize] = 0..0;
                        rows(&own)
                    }
                    Some(_) => None,
                    None => Some(all_rows),
                };
                let is_empty = reviewed.get(n) == Some(&Reviewed::None);
                let Some(rows) = own_rows.filter(|_| is_reviewing || !is_empty)
                else {
                    continue;
                };
                let last = (rows.end as f64 - 1.0) * height;
                if last + height <= view.y0 {
                    continue;
                }
                let in_sight = (view.y0 / height).ceil() * height;
                let top = (rows.start as f64 * height).max(in_sight).min(last);
                placed.push((n, top - view.y0));
            }
            placed
        })
    }

    fn change_box(&self, marks: DiffMarks, n: usize) -> AnyView {
        let config = self.editor.common.config;
        let of = marks.clone();
        let reviewed = Memo::new(move |_| {
            of.reviewed().get(n).copied().unwrap_or(Reviewed::None)
        });
        let named = marks.clone();
        let name = move || {
            let changes = named.changes();
            changes.all().get(n).map(|of| name_of(of, reviewed.get()))
        };
        let press = move || {
            let changes = Effect::untrack(|| marks.changes());
            if let Some(change) = changes.all().get(n) {
                let what = turned(reviewed.get_untracked());
                marks.act_as_a_person(lines_of(change), what);
            }
        };
        let label = name.clone();
        checkbox_of_a_part(move || toggled(reviewed.get()), config)
            .semantics(move |node| node.set_label(label().unwrap_or_default()))
            .on_event_stop(listener::Click, move |_, _| press())
            .style(|s| s.pointer_events_auto().cursor(CursorStyle::Pointer))
            .into_any()
    }
}

impl IntoView for ChangeBoxes {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let config = self.editor.common.config;
        let (gutter_width, icon_padding) = (self.gutter_width, self.icon_padding);
        let editor = self.editor.clone();
        let of = Memo::new(move |_| editor.diff_marks().map(|marks| marks.id()));
        let it = Rc::new(self);
        let boxes = move || {
            let it = it.clone();
            let placed = it.placed();
            let each = move || {
                placed
                    .with(|placed| placed.iter().map(|of| of.0).collect::<Vec<_>>())
            };
            let Some(marks) = Effect::untrack(|| it.editor.diff_marks()) else {
                return Empty::new().into_any();
            };
            keyed_stack(
                each,
                |n| *n,
                move |n| {
                    let top = Memo::new(move |_| {
                        placed.with(|placed| {
                            let of = placed.iter().find(|of| of.0 == n);
                            of.map(|of| of.1)
                        })
                    });
                    Stack::new()
                        .children(it.change_box(marks.clone(), n))
                        .style(move |s| {
                            let config = config.get();
                            let height = config.editor.line_height() as f32;
                            let width =
                                config.ui.icon_size() as f32 + icon_padding * 2.0;
                            s.absolute()
                                .items_center()
                                .justify_center()
                                .margin_left(gutter_width.get() as f32 - width + 1.0)
                                .margin_top(top.get().unwrap_or(-100.0))
                                .size(width, height)
                        })
                },
            )
            .style(|s| s.size_full())
            .into_any()
        };
        Stack::new()
            .children_from(
                move || of.get(),
                move |of| match of {
                    Some(_) => boxes(),
                    None => Empty::new().into_any(),
                },
            )
            .style(|s| s.absolute().size_full().pointer_events_none())
            .debug_name("Change Boxes")
    }
}

/// How far the file of a difference is reviewed, with the box that marks it, on the line with its
/// path.
pub struct FileMark {
    diff: DiffEditorData,
}

impl FileMark {
    pub fn new(diff: DiffEditorData) -> Self {
        Self { diff }
    }
}

impl IntoView for FileMark {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let diff = self.diff;
        let common = diff.right.common.clone();
        let config = common.config;
        let of = diff.clone();
        let name = Memo::new(move |_| of.name_in_review());
        let of = diff.clone();
        let changes: Memo<Option<(usize, usize)>> = Memo::new(move |_| {
            let reviewed = of.marks()?.reviewed();
            let marked = reviewed.iter().filter(|of| **of == Reviewed::All);
            (!reviewed.is_empty()).then_some((marked.count(), reviewed.len()))
        });
        let of = diff.clone();
        let files: RwSignal<_> = common.marking.files;
        let reviewed = Memo::new(move |_| {
            let name = name.get()?;
            if changes.get().is_none() {
                // It has no lines to show, or no change is shown.
                return files.get()?.reviewed(&name);
            }
            let reviewed = of.marks()?.reviewed();
            let is = |what: Reviewed| reviewed.iter().all(|of| *of == what);
            Some(match () {
                () if is(Reviewed::All) => Reviewed::All,
                () if is(Reviewed::None) => Reviewed::None,
                () => Reviewed::Part,
            })
        });
        let shown = Memo::new(move |_| {
            let reviewed = reviewed.get();
            reviewed.filter(|of| common.is_reviewing() || *of != Reviewed::None)
        });
        let press = move || {
            let what = turned(reviewed.get_untracked().unwrap_or_default());
            diff.mark_file(what);
        };
        let count = Label::new(move || {
            let changes = changes.get();
            changes
                .map_or(String::new(), |(marked, all)| format!("{marked} of {all}"))
        })
        .style(move |s| {
            s.color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                .selectable(false)
        });
        let state = move || shown.get().unwrap_or_default();
        let mark = checkbox_of_a_part(move || toggled(state()), config)
            .semantics(move |node| {
                node.set_role(Role::CheckBox);
                node.set_label(format!("File, {}", words(state())));
            })
            .on_event_stop(listener::Click, move |_, _| press())
            .style(|s| s.cursor(CursorStyle::Pointer));
        Stack::horizontal()
            .children((count, mark))
            // It is for the whole difference, and lies in one side of it.
            .on_event_cont(listener::PointerDown, |cx, _| cx.prevent_default())
            .style(move |s| {
                let config = config.get();
                s.items_center()
                    .height(config.editor.line_height() as f32)
                    .border_bottom(1.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .gap(8.0)
                    .padding_horiz(6.0)
                    .flex_shrink(0.0)
                    .apply_if(shown.get().is_none(), |s| s.hide())
            })
            .debug_name("File Mark")
    }
}

/// How far a file is reviewed, at the end of its row. It is a sign and no button.
pub struct RowMark {
    reviewed: Memo<Reviewed>,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl RowMark {
    pub fn new(
        reviewed: Memo<Reviewed>,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self {
        Self { reviewed, config }
    }
}

impl IntoView for RowMark {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self { reviewed, config } = self;
        let shown_for = move |of: Reviewed| {
            move |s: Style| s.apply_if(reviewed.get() != of, |s| s.hide())
        };
        let part = Svg::new(move || config.get().ui_svg(LapceIcons::REVIEW_PART));
        Stack::new()
            .children((
                checkbox_of_a_part(|| Toggled::True, config)
                    .semantics(|node| node.set_role(Role::GenericContainer))
                    .style(shown_for(Reviewed::All)),
                part.style(move |s| {
                    let config = config.get();
                    let size = config.ui.icon_size() as f32;
                    s.size(size, size)
                        .color(config.color(LapceColor::PANEL_FOREGROUND))
                })
                .style(shown_for(Reviewed::Part)),
            ))
            .style(move |s| {
                s.flex_shrink(0.0f32)
                    .items_center()
                    .apply_if(reviewed.get() == Reviewed::None, |s| s.hide())
            })
    }
}

/// The box that marks all files of the list.
pub struct WholeMark {
    review: ReviewData,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl WholeMark {
    pub fn new(review: ReviewData, config: ReadSignal<Arc<LapceConfig>>) -> Self {
        Self { review, config }
    }
}

impl IntoView for WholeMark {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let Self { review, config } = self;
        let of = review.clone();
        let state =
            Memo::new(move |_| of.all_reviewed().unwrap_or_default().state());
        checkbox_of_a_part(move || toggled(state.get()), config)
            .semantics(move |node| {
                node.set_label(format!("All files, {}", words(state.get())));
            })
            .on_event_stop(listener::Click, move |cx, _| {
                let is_held = |event: &Event| match event {
                    Event::Key(key) => key.repeat,
                    _ => false,
                };
                if !cx.triggered_by.is_some_and(is_held) {
                    review.turn_all();
                }
            })
            // Who clicks it goes on with the keys where they are.
            .on_event_cont(listener::PointerDown, |cx, _| cx.prevent_default())
            .style(move |s| navigable(s, &config.get()).cursor(CursorStyle::Pointer))
            .into_any()
    }
}

/// All lines of both texts.
pub fn all_lines() -> [Lines; 2] {
    [Lines::all(), Lines::all()]
}
