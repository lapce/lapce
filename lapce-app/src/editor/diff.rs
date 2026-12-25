use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::atomic,
};

use floem::{
    ParentView, View,
    event::listener,
    kurbo::{Point, Vec2},
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, Scope, SignalGet, SignalTrack,
        SignalUpdate, SignalWith,
    },
    style::CursorStyle,
    views::{
        Clip, Decorators, Empty, Label, Stack, Svg,
        editor::{
            Editor,
            id::EditorId,
            text::{Document, WrapMethod},
            visual_line::ResolvedWrap,
        },
    },
};
use lapce_core::{
    buffer::{
        diff::{DiffExpand, DiffLines, expand_diff_lines},
        rope_text::RopeText,
    },
    cursor::{Cursor, CursorAffinity, CursorMode},
};
use lapce_rpc::{buffer::BufferId, proxy::ProxyResponse};
use lapce_xi_rope::Rope;
use serde::{Deserialize, Serialize};

use super::{
    EditorData, EditorViewKind,
    diff_lines::{
        Moved, diff_lines, hide_far_lines, hide_what_was_hidden, moved_line,
        show_line,
    },
    diff_rows::{DiffRows, Place, Side},
};
use crate::{
    config::{color::LapceColor, icon::LapceIcons},
    doc::{Doc, DocContent},
    id::{DiffEditorId, EditorTabId},
    keyed_stack::keyed_stack,
    main_split::{Editors, MainSplitData},
    wave::wave_box,
    window_tab::CommonData,
};

/// What an editor knows of the diff it is a side of.
#[derive(Clone)]
pub struct DiffInfo {
    pub is_right: bool,
    pub changes: ReadSignal<Vec<DiffLines>>,
    pub rows: Memo<Rc<DiffRows>>,
}

impl DiffInfo {
    pub fn side(&self) -> Side {
        Side::right(self.is_right)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DiffEditorInfo {
    pub left_content: DocContent,
    pub right_content: DocContent,
}

impl DiffEditorInfo {
    pub fn to_data(
        &self,
        data: MainSplitData,
        editor_tab_id: EditorTabId,
    ) -> DiffEditorData {
        let cx = data.scope.create_child();

        let diff_editor_id = DiffEditorId::next();

        let new_doc = {
            let data = data.clone();
            let common = data.common.clone();
            move |content: &DocContent| match content {
                DocContent::File { path, .. } => {
                    let (doc, _) = data.get_doc(path.clone(), None);
                    doc
                }
                DocContent::Local => {
                    Rc::new(Doc::new_local(cx, data.editors, common.clone()))
                }
                DocContent::History(history) => {
                    let doc = Doc::new_history(
                        cx,
                        content.clone(),
                        data.editors,
                        common.clone(),
                    );
                    let doc = Rc::new(doc);

                    {
                        let doc = doc.clone();
                        let send = cx.create_sender(move |result| {
                            if let Ok(ProxyResponse::BufferHeadResponse {
                                content,
                                ..
                            }) = result
                            {
                                doc.init_content(Rope::from(content));
                            }
                        });
                        common.proxy.get_buffer_head(
                            history.path.clone(),
                            move |result| {
                                send(result);
                            },
                        );
                    }

                    doc
                }
                DocContent::Scratch { name, .. } => {
                    let doc_content = DocContent::Scratch {
                        id: BufferId::next(),
                        name: name.to_string(),
                    };
                    let doc = Doc::new_content(
                        cx,
                        doc_content,
                        data.editors,
                        common.clone(),
                    );
                    let doc = Rc::new(doc);
                    data.scratch_docs.update(|scratch_docs| {
                        scratch_docs.insert(name.to_string(), doc.clone());
                    });
                    doc
                }
            }
        };

        let left_doc = new_doc(&self.left_content);
        let right_doc = new_doc(&self.right_content);

        let diff_editor_data = DiffEditorData::new(
            cx,
            diff_editor_id,
            editor_tab_id,
            left_doc,
            right_doc,
            data.editors,
            data.common.clone(),
        );

        data.diff_editors.update(|diff_editors| {
            diff_editors.insert(diff_editor_id, diff_editor_data.clone());
        });

        diff_editor_data
    }
}

#[derive(Clone)]
pub struct DiffEditorData {
    pub id: DiffEditorId,
    pub editor_tab_id: RwSignal<EditorTabId>,
    pub scope: Scope,
    pub left: EditorData,
    pub right: EditorData,
    pub confirmed: RwSignal<bool>,
    pub focus_right: RwSignal<bool>,
    changes: RwSignal<Vec<DiffLines>>,
    rows: Memo<Rc<DiffRows>>,
}

/// A text, and the document and the revision it is of.
#[derive(Clone)]
struct Text {
    rope: Rope,
    of: (BufferId, u64),
}

impl DiffEditorData {
    pub fn new(
        cx: Scope,
        id: DiffEditorId,
        editor_tab_id: EditorTabId,
        left_doc: Rc<Doc>,
        right_doc: Rc<Doc>,
        editors: Editors,
        common: Rc<CommonData>,
    ) -> Self {
        let cx = cx.create_child();
        let confirmed = cx.create_rw_signal(false);

        let [left, right] = [left_doc, right_doc].map(|doc| {
            editors.make_from_doc(
                cx,
                doc,
                None,
                Some((editor_tab_id, id)),
                Some(confirmed),
                common.clone(),
            )
        });

        let changes = cx.create_rw_signal(Vec::new());
        let data = Self {
            id,
            editor_tab_id: cx.create_rw_signal(editor_tab_id),
            scope: cx,
            changes,
            rows: rows(cx, changes.read_only(), [&left, &right]),
            left,
            right,
            confirmed,
            focus_right: cx.create_rw_signal(true),
        };

        data.listen_diff_changes();

        data
    }

    pub fn diff_editor_info(&self) -> DiffEditorInfo {
        DiffEditorInfo {
            left_content: self.left.doc().content.get_untracked(),
            right_content: self.right.doc().content.get_untracked(),
        }
    }

    pub fn copy(
        &self,
        cx: Scope,
        editor_tab_id: EditorTabId,
        diff_editor_id: EditorId,
        editors: Editors,
    ) -> Self {
        let cx = cx.create_child();
        let confirmed = cx.create_rw_signal(true);

        let [left, right] = [&self.left, &self.right].map(|editor_data| {
            editors
                .make_copy(
                    editor_data.id(),
                    cx,
                    None,
                    Some((editor_tab_id, diff_editor_id)),
                    Some(confirmed),
                )
                .unwrap()
        });

        let changes = cx.create_rw_signal(Vec::new());
        let diff_editor = DiffEditorData {
            scope: cx,
            changes,
            rows: rows(cx, changes.read_only(), [&left, &right]),
            id: diff_editor_id,
            editor_tab_id: cx.create_rw_signal(editor_tab_id),
            focus_right: cx.create_rw_signal(true),
            left,
            right,
            confirmed,
        };

        diff_editor.listen_diff_changes();
        diff_editor
    }

    fn listen_diff_changes(&self) {
        let cx = self.scope;
        let shown = self.changes;
        let rows = self.rows;
        let sides = [self.left.clone(), self.right.clone()];

        let revs = sides.clone().map(|side| {
            cx.create_memo(move |_| {
                let doc = side.doc_signal().get();
                (doc.content.get(), doc.buffer.with(|b| b.rev()))
            })
        });

        // The texts that `shown` is of, once both have been loaded.
        let shown_of: Rc<RefCell<Option<[Text; 2]>>> = Rc::default();
        let moved: Rc<RefCell<[Moved; 2]>> = Rc::default();
        let latest = Rc::new(Cell::new(0_u64));
        let leaves_view = Rc::new(Cell::new(false));

        let goes_to = Rc::new(Cell::new(None));
        self.scroll_as_one(goes_to.clone());
        self.keep_first_line(moved.clone(), leaves_view.clone(), goes_to);
        self.keep_caret_shown(shown_of.clone(), leaves_view.clone());

        cx.create_effect(move |_| {
            revs.iter().for_each(|rev| rev.track());
            let docs = sides.each_ref().map(|side| side.doc());
            let both_loaded = docs.iter().all(|doc| doc.loaded());
            let [
                (left, left_rev, left_atomic),
                (right, right_rev, right_atomic),
            ] = docs.map(|doc| {
                doc.buffer.with_untracked(|buffer| {
                    (buffer.text().clone(), buffer.rev(), buffer.atomic_rev())
                })
            });
            let texts = [(left, left_rev), (right, right_rev)];
            let texts = [0, 1].map(|i| Text {
                rope: texts[i].0.clone(),
                of: (sides[i].doc().buffer_id, texts[i].1),
            });

            latest.set(latest.get() + 1);
            let request = latest.get();
            // Other documents than before are a diff that opens, and not an edit.
            let same_docs =
                |shown: &[Text; 2]| (0..2).all(|i| shown[i].of.0 == texts[i].of.0);
            let before = shown_of.borrow().clone().filter(same_docs);

            let send = {
                let kinds = sides.each_ref().map(|side| side.kind);
                let (left_atomic, right_atomic) =
                    (left_atomic.clone(), right_atomic.clone());
                let latest = latest.clone();
                let shown_of = shown_of.clone();
                let moved = moved.clone();
                let leaves_view = leaves_view.clone();
                let sides = sides.clone();
                let texts = texts.clone();
                cx.create_sender(
                    move |new: Option<(Vec<DiffLines>, Option<[Moved; 2]>)>| {
                        let Some((mut changes, lines_moved)) = new else {
                            return;
                        };
                        if latest.get() != request
                            || left_atomic.load(atomic::Ordering::Acquire)
                                != left_rev
                            || right_atomic.load(atomic::Ordering::Acquire)
                                != right_rev
                        {
                            return;
                        }

                        let opens = both_loaded && lines_moved.is_none();
                        if let Some(lines_moved) = lines_moved {
                            changes = shown.with_untracked(|old| {
                                hide_what_was_hidden(old, &lines_moved, &changes)
                            });
                            moved.replace(lines_moved);
                        }
                        if both_loaded {
                            shown_of.replace(Some(texts));
                        }
                        if opens {
                            leaves_view.set(true);
                        }
                        Effect::batch(|| {
                            shown.set(changes);
                            for (kind, is_right) in kinds.iter().zip([false, true]) {
                                if kind.with_untracked(EditorViewKind::is_normal) {
                                    kind.set(EditorViewKind::Diff(DiffInfo {
                                        is_right,
                                        changes: shown.read_only(),
                                        rows,
                                    }));
                                }
                            }
                            if opens {
                                let rows = rows.get_untracked();
                                for (editor, side) in sides.iter().zip(Side::BOTH) {
                                    go_to_first_change(editor, &rows, side);
                                }
                            }
                        });
                    },
                )
            };

            rayon::spawn(move || {
                let diff =
                    |texts: [&Rope; 2]| diff_lines(texts, right_rev, &right_atomic);
                let new = diff([&texts[0].rope, &texts[1].rope]).and_then(
                    |mut changes| {
                        hide_far_lines(&mut changes);
                        let Some(before) = before else {
                            return Some((changes, None));
                        };
                        let mut moved = [None, None];
                        for (i, moved) in moved.iter_mut().enumerate() {
                            if before[i].of != texts[i].of {
                                let texts = [&before[i].rope, &texts[i].rope];
                                *moved = Some(diff(texts)?);
                            }
                        }
                        Some((changes, Some(moved)))
                    },
                );
                send(new);
            });
        });
    }

    /// Has each side follow when the other is scrolled. `goes_to` is the height at which both are
    /// about to be, if they were sent somewhere.
    fn scroll_as_one(&self, goes_to: Rc<Cell<Option<f64>>>) {
        let sides = [self.left.clone(), self.right.clone()];
        let rows = self.rows;
        // In one effect: with one for each side, two that move at once would swap their places
        // for ever.
        self.scope.create_effect(move |both_at: Option<Point>| {
            let views = sides.each_ref().map(|side| side.viewport().get());
            let [left, right] = views.map(|view| view.origin());
            if let Some(to) = goes_to.get() {
                // Content that got shorter can hold a side at its end until it goes there.
                let end = scroll_end(&sides[1], &rows.get_untracked());
                let from = both_at.unwrap_or_default().y;
                let waits = |at: Point| {
                    at.y == to || at.y == from || (at.y - end).abs() < 1.0
                };
                if [left.y, right.y] != [to; 2] && waits(left) && waits(right) {
                    return both_at.unwrap_or_default();
                }
                goes_to.set(None);
            }
            if left == right {
                return left;
            }
            let (to, follower) = match both_at == Some(right) {
                true => (left, &sides[1]),
                false => (right, &sides[0]),
            };
            follower.scroll_to().set(Some(to.to_vec2()));
            to
        });
    }

    /// Scrolls so that the first line in view stays the first when lines above it get other rows.
    /// `moved` says where the lines went if the rows are those of another text. With
    /// `leaves_view` the view goes to a caret instead.
    fn keep_first_line(
        &self,
        moved: Rc<RefCell<[Moved; 2]>>,
        leaves_view: Rc<Cell<bool>>,
        goes_to: Rc<Cell<Option<f64>>>,
    ) {
        let rows = self.rows;
        let sides = [self.left.clone(), self.right.clone()];
        // The line that was kept last, and the height the view had with it. A width can come to the
        // two sides one after the other, and the line is to be the same for both.
        let kept: Cell<Option<(f64, Side, usize)>> = Cell::new(None);

        self.scope
            .create_effect(move |before: Option<Rc<DiffRows>>| {
                let now = rows.get();
                let moved = moved.take();
                let leaves_view = leaves_view.take();
                let changed = |before: &Rc<DiffRows>| *before != now && !leaves_view;
                let Some(before) = before.filter(changed) else {
                    return now;
                };
                let line_height = sides[1].line_height();
                let viewport = sides[1].viewport().get_untracked();
                // The rows can change more than once before the view is where it was sent.
                let top = goes_to.get().unwrap_or(viewport.y0);
                let row = (top / line_height).max(0.0) as usize;
                let line_at = |side: Side| match before.at(side, row) {
                    Place::Line { line, .. } => Some(line),
                    Place::Bar { .. } => {
                        let bar = before.bars().find(|bar| bar.0 == row)?;
                        Some(bar.1[side as usize])
                    }
                    _ => None,
                };
                let first = kept
                    .take()
                    .filter(|(at, side, line)| {
                        *at == top && line_at(*side) == Some(*line)
                    })
                    .map(|(_, side, line)| (side, line))
                    .or_else(|| {
                        let mut sides = [Side::Right, Side::Left].into_iter();
                        sides.find_map(|side| Some((side, line_at(side)?)))
                    });
                let Some((side, line)) = first else {
                    return now;
                };
                let to = moved_line(&moved[side as usize], line);
                let rows_of = |rows: &DiffRows, line: usize| {
                    rows.rows_or_bar(side, line).or_else(|| {
                        rows.rows_or_bar(side, rows.shown(side, line, true)?)
                    })
                };
                let (Some(old), Some(new)) =
                    (rows_of(&before, line), rows_of(&now, to))
                else {
                    return now;
                };
                // The line can have fewer rows than there were above the view.
                let row_now = new.start + (row - old.start).min(new.len() - 1);
                let to_top = top + (row_now as f64 - row as f64) * line_height;
                let to_top = to_top.min(scroll_end(&sides[1], &now)).max(0.0);
                kept.set(Some((to_top, side, to)));
                if to_top != top {
                    goes_to.set((to_top != viewport.y0).then_some(to_top));
                    for editor in &sides {
                        let x = editor.viewport().get_untracked().x0;
                        editor.scroll_to().set(Some(Vec2::new(x, to_top)));
                    }
                }
                now
            });
    }

    /// Shows the line of a caret that has gone to a hidden one.
    fn keep_caret_shown(
        &self,
        shown_of: Rc<RefCell<Option<[Text; 2]>>>,
        leaves_view: Rc<Cell<bool>>,
    ) {
        let changes = self.changes;
        let rows = self.rows;
        for (editor, side) in [&self.left, &self.right].into_iter().zip(Side::BOTH) {
            let editor = editor.clone();
            let shown_of = shown_of.clone();
            let leaves_view = leaves_view.clone();
            self.scope.create_effect(move |_| {
                let cursor = editor.cursor().get();
                changes.track();
                // The blocks can be those of the text before an edit.
                let is_current = shown_of.borrow().as_ref().is_some_and(|texts| {
                    let doc = editor.doc();
                    texts[side as usize].of == (doc.buffer_id, doc.rev())
                });
                if !is_current {
                    return;
                }
                let carets = match &cursor.mode {
                    CursorMode::Insert(selection) => selection
                        .regions()
                        .iter()
                        .map(|region| region.end)
                        .collect(),
                    _ => vec![cursor.offset()],
                };
                for offset in carets {
                    let line = editor.editor.line_of_offset(offset);
                    if rows.with_untracked(|rows| rows.hides(side, line)) {
                        leaves_view.set(true);
                        let is_right = side == Side::Right;
                        changes.update(|changes| {
                            *changes = show_line(changes, is_right, line);
                        });
                    }
                }
            });
        }
    }
}

/// How far a side that shows `rows` can be scrolled down.
fn scroll_end(side: &EditorData, rows: &DiffRows) -> f64 {
    let style = side.editor.es;
    let last = match style.with_untracked(|style| style.scroll_beyond_last_line()) {
        true => side.line_height(),
        false => side.viewport().get_untracked().height(),
    };
    (rows.height() as f64 * side.line_height() - last).max(0.0)
}

/// Puts the caret of a diff that has just opened on the first change, if it was not put anywhere.
fn go_to_first_change(editor: &EditorData, rows: &DiffRows, side: Side) {
    let is_at_the_start =
        |cursor: &Cursor| cursor.offset() == 0 && cursor.start_offset() == 0;
    if !editor.cursor().with_untracked(is_at_the_start) {
        return;
    }
    let Some(row) = rows.changes().next() else {
        return;
    };
    let line = match rows.at(side, row) {
        Place::Line { line, .. } => Some(line),
        Place::Hatch { line } => line,
        _ => None,
    };
    if let Some(line) = line.filter(|line| *line > 0) {
        let offset = editor.editor.offset_of_line(line);
        editor.cursor().update(|cursor| {
            cursor.set_offset(offset, CursorAffinity::Backward, false, false)
        });
    }
}

/// Where the lines of a diff stand, counted from the layouts of the lines it shows.
fn rows(
    cx: Scope,
    changes: ReadSignal<Vec<DiffLines>>,
    sides: [&EditorData; 2],
) -> Memo<Rc<DiffRows>> {
    let sides = sides.map(|side| {
        let editor = side.editor.clone();
        let doc = side.doc_signal();
        let config = side.common.config;
        // The table does not change with the scroll offset.
        let wrap = {
            let editor = editor.clone();
            cx.create_memo(move |_| Wrap(resolved_wrap(&editor)))
        };
        move || {
            doc.get().cache_rev().track();
            config.track();
            editor.floem_style_id.track();
            // floem's own effect may come after this.
            editor.lines().set_wrap(wrap.get().0);
            let editor = editor.clone();
            let last_line = editor.last_line();
            move |line: usize| {
                // Until the changes of an edit are there, those before it can name lines that
                // are gone.
                if line > last_line {
                    return 1;
                }
                // Without telling of the layout: what is made of it here is all there is to do.
                editor.text_layout_trigger(line, false).line_count()
            }
        }
    });
    cx.create_memo(move |_| {
        let [left, right] = &sides;
        let (left, right) = (left(), right());
        Rc::new(changes.with(|changes| {
            DiffRows::new(changes, |side, line| match side {
                Side::Left => left(line),
                Side::Right => right(line),
            })
        }))
    })
}

#[derive(Clone, Copy)]
struct Wrap(ResolvedWrap);

impl PartialEq for Wrap {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

/// The wrap floem gives `editor`'s lines, from what it is made of.
pub(super) fn resolved_wrap(editor: &Editor) -> ResolvedWrap {
    /// As in floem.
    const MIN_WRAPPED_WIDTH: f32 = 100.0;

    match editor.es.with(|es| es.wrap_method()) {
        WrapMethod::WrapWidth { width } => ResolvedWrap::Width(width),
        WrapMethod::EditorWidth => ResolvedWrap::Width(
            (editor.viewport.with(|viewport| viewport.width()) as f32)
                .max(MIN_WRAPPED_WIDTH),
        ),
        _ => ResolvedWrap::None,
    }
}

/// Shows more of the lines hidden from the left side's line `hidden` on.
fn expand(changes: &mut [DiffLines], hidden: usize, more: DiffExpand) {
    let block = changes.iter().find_map(|change| match change {
        DiffLines::Both(both) => {
            let skip = both.skip.as_ref()?;
            (both.left.start + skip.start == hidden).then_some(both.left.start)
        }
        _ => None,
    });
    if let Some(block) = block {
        expand_diff_lines(changes, block, more, false);
    }
}

/// The lines a bar stands for.
#[derive(Clone, PartialEq)]
struct HiddenLines {
    left: usize,
    right: usize,
    lines: usize,
}

pub fn diff_show_more_section_view(diff: &DiffEditorData) -> impl View + use<> {
    let (changes, rows) = (diff.changes, diff.rows);
    let right_editor = &diff.right;
    let right_text = right_editor.editor.clone();
    let viewport = right_editor.viewport();
    let config = right_editor.common.config;

    let each_fn = move || {
        rows.with(|rows| {
            rows.bars()
                .map(|(_, [left, right], lines)| HiddenLines { left, right, lines })
                .collect::<Vec<_>>()
        })
    };

    let key_fn =
        move |hidden: &HiddenLines| (hidden.left, hidden.right, hidden.lines);

    let view_fn = move |section: HiddenLines| {
        Stack::new()
            .children((
                wave_box().style(move |s| {
                    s.absolute()
                        .size_full()
                        .color(config.get().color(LapceColor::PANEL_BACKGROUND))
                }),
                Label::new(move || format!("{} Hidden Lines", section.lines)),
                Label::new(|| "|".to_string()).style(|s| s.margin_left(10.0)),
                Stack::new()
                    .children((
                        Svg::new(move || config.get().ui_svg(LapceIcons::FOLD))
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                s.size(size, size).color(
                                    config.color(LapceColor::EDITOR_FOREGROUND),
                                )
                            }),
                        Label::new(|| "Expand All".to_string())
                            .style(|s| s.margin_left(6.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| {})
                    .on_event_stop(listener::Click, move |_event, _| {
                        changes.update(|changes| {
                            expand(changes, section.left, DiffExpand::All)
                        });
                    })
                    .style(|s| {
                        s.margin_left(10.0)
                            .height_full()
                            .items_center()
                            .hover(|s| s.cursor(CursorStyle::Pointer))
                    }),
                Label::new(|| "|".to_string()).style(|s| s.margin_left(10.0)),
                Stack::new()
                    .children((
                        Svg::new(move || config.get().ui_svg(LapceIcons::FOLD_UP))
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                s.size(size, size).color(
                                    config.color(LapceColor::EDITOR_FOREGROUND),
                                )
                            }),
                        Label::new(|| "Expand Up".to_string())
                            .style(|s| s.margin_left(6.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| {})
                    .on_event_stop(listener::Click, move |_event, _| {
                        changes.update(|changes| {
                            expand(changes, section.left, DiffExpand::Up(10))
                        });
                    })
                    .style(move |s| {
                        s.margin_left(10.0)
                            .height_full()
                            .items_center()
                            .hover(|s| s.cursor(CursorStyle::Pointer))
                    }),
                Label::new(|| "|".to_string()).style(|s| s.margin_left(10.0)),
                Stack::new()
                    .children((
                        Svg::new(move || config.get().ui_svg(LapceIcons::FOLD_DOWN))
                            .style(move |s| {
                                let config = config.get();
                                let size = config.ui.icon_size() as f32;
                                s.size(size, size).color(
                                    config.color(LapceColor::EDITOR_FOREGROUND),
                                )
                            }),
                        Label::new(|| "Expand Down".to_string())
                            .style(|s| s.margin_left(6.0)),
                    ))
                    .on_event_stop(listener::PointerDown, move |_, _| {})
                    .on_event_stop(listener::Click, move |_event, _| {
                        changes.update(|changes| {
                            expand(changes, section.left, DiffExpand::Down(10))
                        });
                    })
                    .style(move |s| {
                        s.margin_left(10.0)
                            .height_full()
                            .items_center()
                            .hover(|s| s.cursor(CursorStyle::Pointer))
                    }),
            ))
            .on_event(listener::PointerWheel, {
                let right_text = right_text.clone();
                move |cx, _| crate::pointer::wheel_to_text(cx, &right_text)
            })
            .style(move |s| {
                let line_height = config.get().editor.line_height();
                let row = rows.with(|rows| {
                    let here =
                        |bar: &(usize, [usize; 2], usize)| bar.1[1] == section.right;
                    rows.bars().find(here).map(|bar| bar.0)
                });
                let viewport = viewport.get();
                let y = row.map(|row| (row * line_height) as f64);
                let Some(y) = y.filter(|y| {
                    y + line_height as f64 > viewport.y0 && *y < viewport.y1
                }) else {
                    return s.hide();
                };
                let y = y - viewport.y0;

                s.absolute()
                    .width_full()
                    .height(line_height as f32)
                    .justify_center()
                    .items_center()
                    .margin_top(y)
                    .pointer_events_auto()
                    .hover(|s| s.cursor(CursorStyle::Default))
            })
    };

    Stack::new()
        .children((
            Empty::new().style(move |s| {
                s.height(config.get().editor.line_height() as f32 + 1.0)
            }),
            Clip::new()
                .children(
                    keyed_stack(each_fn, key_fn, view_fn)
                        .style(|s| s.flex_col().size_full()),
                )
                .style(|s| s.size_full()),
        ))
        .style(|s| s.absolute().flex_col().size_full().pointer_events_none())
        .debug_name("Diff Show More Section")
}
