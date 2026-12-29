//! The tab of a difference, and the switch between the views of it.

use std::{rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView, ParentView, View,
    accesskit::Role,
    event::listener,
    reactive::{
        Effect, Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith,
    },
    views::{Decorators, Label, Stack},
};

use super::{
    EditorData,
    diff::{DiffEditorData, Front, diff_show_more_section_view},
    diff_rows::Side,
    unified::DiffView,
    view::{editor_container_view, find_view},
};
use crate::{
    action_button::{Action, ActionButton, ActionKey},
    app::{clickable_icon_base, tooltip_label},
    command::LapceWorkbenchCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    review::mark::Reviewed,
    window_tab::{Focus, WindowTabData},
};

/// The two sides of a difference beside each other, one side, or one column of both.
pub struct DiffTab {
    tab: Rc<WindowTabData>,
    diff: DiffEditorData,
}

impl DiffTab {
    pub fn new(tab: Rc<WindowTabData>, diff: DiffEditorData) -> Self {
        Self { tab, diff }
    }

    /// Whether its group of tabs has the focus.
    fn is_active(&self) -> impl Fn(bool) -> bool + Copy + 'static {
        let focus = self.tab.common.focus;
        let active_tab = self.tab.main_split.active_editor_tab;
        let own_tab = self.diff.editor_tab_id;
        move |tracked: bool| {
            let is_active = move || {
                focus.get() == Focus::Workbench
                    && active_tab.get() == Some(own_tab.get())
            };
            if tracked {
                is_active()
            } else {
                Effect::untrack(is_active)
            }
        }
    }

    fn editor(
        &self,
        editor: &EditorData,
        name: &'static str,
        has_focus: impl Fn() -> bool + Copy + 'static,
    ) -> AnyView {
        editor_container_view(
            self.tab.clone(),
            self.tab.common.workspace.clone(),
            takes_keys(self.is_active(), has_focus),
            RwSignal::new(editor.clone()),
        )
        .debug_name(name)
        .into_any()
    }

    fn side(&self, side: Side) -> impl View + use<> {
        let focus_right = self.diff.focus_right;
        let is_right = side == Side::Right;
        let (editor, name) = match side {
            Side::Left => (&self.diff.left, "Left Editor"),
            Side::Right => (&self.diff.right, "Right Editor"),
        };
        Stack::new()
            .children(
                self.editor(editor, name, move || focus_right.get() == is_right),
            )
            .on_event_cont(listener::PointerDown, move |cx, _| {
                if !cx.is_default_prevented() {
                    focus_right.set(is_right);
                }
            })
            .style(|s| s.height_full().flex_grow(1.0f32).flex_basis(0.0))
    }

    /// The bars to find and replace in the editors beside each other, over their bars of hidden
    /// lines.
    fn find_bars(&self, front: Front) -> impl View + use<> {
        let config = self.tab.common.config;
        let focus_right = self.diff.focus_right;
        let of = |editor: &EditorData, side: Option<Side>| {
            let has_focus = move || {
                side.is_none_or(|side| focus_right.get() == (side == Side::Right))
            };
            let bar = find_view(
                self.tab.clone(),
                RwSignal::new(editor.clone()),
                takes_keys(self.is_active(), has_focus),
            );
            Stack::new()
                .children(bar)
                .style(|s| s.flex_grow(1.0f32).flex_basis(0.0))
                .into_any()
        };
        let of_side = |side: Side| match side {
            Side::Left => of(&self.diff.left, Some(side)),
            Side::Right => of(&self.diff.right, Some(side)),
        };
        let bars = match front {
            Front::Sides => Side::BOTH.map(of_side).into(),
            Front::One(side) => vec![of_side(side)],
            Front::Both => {
                let editor = Effect::untrack(|| self.diff.editor_in_front().clone());
                vec![of(&editor, None)]
            }
        };
        Stack::new().children(bars).style(move |s| {
            let editor = &config.get().editor;
            let crumbs = match editor.show_bread_crumbs {
                true => editor.line_height(),
                false => 0,
            };
            s.absolute()
                .size_full()
                .padding_top(crumbs as f32)
                .pointer_events_none()
        })
    }

    fn body(&self, front: Front) -> AnyView {
        let config = self.tab.common.config;
        let body = match front {
            Front::Sides => Stack::new().children((
                self.side(Side::Left).style(move |s| {
                    let color = config.get().color(LapceColor::LAPCE_BORDER);
                    s.border_right(1.0).border_color(color)
                }),
                self.side(Side::Right),
                diff_show_more_section_view(&self.diff),
                self.find_bars(front),
            )),
            Front::One(side) => Stack::new().children((
                self.side(side),
                NoText::new(self.tab.clone(), self.diff.clone()),
                self.find_bars(front),
            )),
            Front::Both => {
                let editor = Effect::untrack(|| self.diff.editor_in_front().clone());
                Stack::new().children((
                    self.editor(&editor, "Unified Editor", || true)
                        .style(|s| s.size_full()),
                    diff_show_more_section_view(&self.diff),
                    self.find_bars(front),
                ))
            }
        };
        body.style(|s| s.size_full()).into_any()
    }
}

impl IntoView for DiffTab {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Self::Intermediate {
        let diff = self.diff.clone();
        Stack::new()
            .children_from(
                move || diff.front(),
                move |front| {
                    self.diff.views_are_new();
                    self.body(front)
                },
            )
            .style(|s| s.size_full())
    }
}

/// What stands in the place of the text of a file that has none, over the editor, which has the
/// keys. A note comes where the button is.
struct NoText {
    tab: Rc<WindowTabData>,
    diff: DiffEditorData,
}

impl NoText {
    fn new(tab: Rc<WindowTabData>, diff: DiffEditorData) -> Self {
        Self { tab, diff }
    }
}

impl IntoView for NoText {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Self::Intermediate {
        let common = self.tab.common.clone();
        let config = common.config;
        let words =
            Label::new(|| "This file has no text to compare.").style(move |s| {
                s.height(config.get().editor.line_height() as f32)
                    .items_center()
                    .color(config.get().color(LapceColor::EDITOR_FOREGROUND))
                    .selectable(false)
            });
        let (files, diff) = (common.marking.files, self.diff.clone());
        let is_open = Memo::new(move |_| {
            let name = diff.name_in_review();
            let reviewed = files.get().zip(name);
            let reviewed = reviewed.and_then(|(files, name)| files.reviewed(&name));
            reviewed.is_some_and(|of| of != Reviewed::All)
        });
        let note = common.caret_note;
        let is_there = Memo::new(move |_| {
            is_open.get() && common.is_reviewing() && note.with(Option::is_none)
        });
        let button = {
            let tab = self.tab.clone();
            ActionButton::new(&self.tab.common, move || {
                is_there.get().then(|| Action {
                    name: "Mark File as Reviewed".to_string(),
                    key: ActionKey::Of(LapceWorkbenchCommand::MarkChange.into()),
                })
            })
            .on_press(move || tab.review.mark_file())
        };
        let diff = self.diff;
        Stack::vertical()
            .children((words, button))
            // The keys stay with the editor.
            .on_event_stop(listener::PointerDown, |cx, _| cx.prevent_default())
            .style(move |s| {
                let config = config.get();
                let height = config.editor.line_height() as f32;
                let crumbs = if config.editor.show_bread_crumbs {
                    height
                } else {
                    0.0
                };
                s.absolute()
                    .inset_top(crumbs)
                    .inset_bottom(0.0)
                    .width_full()
                    .items_start()
                    .padding_horiz(10.0)
                    .gap(4.0)
                    .background(config.color(LapceColor::EDITOR_BACKGROUND))
                    .apply_if(!diff.shows_no_text(), |s| s.hide())
            })
            .debug_name("No Text")
    }
}

/// Three buttons, with the view on that a difference has. Off for a file that has one view
/// whatever is chosen.
pub struct ViewSwitch {
    tab: Rc<WindowTabData>,
    diff: DiffEditorData,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl ViewSwitch {
    pub fn new(tab: Rc<WindowTabData>, diff: DiffEditorData) -> Self {
        Self {
            config: tab.common.config,
            tab,
            diff,
        }
    }

    fn button(&self, view: DiffView) -> impl View + use<> {
        let (icon, name, command) = match view {
            DiffView::SideBySide => (
                LapceIcons::DIFF_SIDE_BY_SIDE,
                "Side by Side",
                LapceWorkbenchCommand::DiffSideBySide,
            ),
            DiffView::Unified => (
                LapceIcons::DIFF_UNIFIED,
                "Unified",
                LapceWorkbenchCommand::DiffUnified,
            ),
            DiffView::FullFile => (
                LapceIcons::DIFF_FULL_FILE,
                "Full File",
                LapceWorkbenchCommand::DiffFullFile,
            ),
        };
        let chosen = self.tab.common.diff_view;
        let only_view = self.diff.only_view;
        let only = move || only_view.get();
        let is_on = move || only().is_none() && chosen.get() == view;
        let tab = self.tab.clone();
        let config = self.config;
        let words = move || only().map_or(name, |only| only.words());
        let button = clickable_icon_base(
            move || icon,
            Some(move || tab.run_workbench_command(command.clone(), None)),
            is_on,
            move || only().is_some(),
            config,
        )
        // The path beside it is as high in an editor without the switch.
        .style(move |s| {
            let height = config.get().editor.line_height() as f32;
            s.padding_vert(1.0).max_height(height)
        })
        .semantics(move |node| {
            node.set_role(Role::Button);
            node.set_label(words().to_string());
            node.set_selected(is_on());
        });
        tooltip_label(config, button, words)
    }
}

impl IntoView for ViewSwitch {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Self::Intermediate {
        let config = self.config;
        let views = [DiffView::SideBySide, DiffView::Unified, DiffView::FullFile];
        Stack::horizontal()
            .children(Vec::from(views.map(|view| self.button(view).into_any())))
            .style(move |s| {
                let config = config.get();
                // The line under the path goes on under it.
                s.items_center()
                    .height(config.editor.line_height() as f32)
                    .border_bottom(1.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .gap(4.0)
                    .padding_horiz(6.0)
                    .flex_shrink(0.0)
            })
            // It is for the whole difference, and lies in one side of it.
            .on_event_cont(listener::PointerDown, |cx, _| cx.prevent_default())
            .debug_name("Diff View Switch")
    }
}

/// Whether the keys go to an editor of a difference that `is_active`, which `has_focus` in it.
fn takes_keys(
    is_active: impl Fn(bool) -> bool + Copy + 'static,
    has_focus: impl Fn() -> bool + Copy + 'static,
) -> impl Fn(bool) -> bool + Copy + 'static {
    move |tracked| {
        is_active(tracked)
            && match tracked {
                true => has_focus(),
                false => Effect::untrack(has_focus),
            }
    }
}
