//! A line under the caret for a command that can't do what it is for.

use std::{borrow::Cow, path::PathBuf, rc::Rc};

use floem::{
    AnyView, IntoView, ParentView,
    accesskit::Live,
    event::listener,
    peniko::kurbo::{Point, Size, Vec2},
    reactive::{RwSignal, SignalGet, SignalUpdate, SignalWith},
    taffy::FlexWrap,
    views::{Decorators, Label, Stack, editor::id::EditorId},
};
use lapce_core::{command::FocusCommand, cursor::CursorAffinity};

use crate::{
    action_button::{Action, ActionButton, ActionKey},
    alert::wrapped,
    command::LapceWorkbenchCommand,
    config::color::LapceColor,
    editor::diff::OnlyView,
    review::{Step, commented::NoComment},
    window_tab::WindowTabData,
};

const PADDING: f64 = 6.0;
const PADDING_LEFT: f64 = 10.0;
const BORDER: f64 = 1.0;
const AROUND_WORDS: f64 = PADDING_LEFT + PADDING + 2.0 * BORDER;

/// Why a text takes no edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// Review is on.
    InReview,
    /// The text is a side of the difference of a file that is deleted.
    Deleted,
    /// The text is the old side of a difference, which takes no edit with review off either.
    Old,
    /// The text is that of both sides of a difference.
    OneColumn,
    /// The text is that of git's index, of a file that a sparse checkout leaves out.
    NotOnDisk,
}

impl ReadOnly {
    pub const fn words(self) -> &'static str {
        match self {
            ReadOnly::InReview => "Read only in review.",
            ReadOnly::Deleted => "Read only: this file is deleted.",
            ReadOnly::Old => "Read only: this is the old text.",
            ReadOnly::OneColumn => "Read only in this view.",
            ReadOnly::NotOnDisk => "Read only: this file is not on disk.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    ReadOnly(ReadOnly),
    /// There is no change further on in the file. `file` is the one that has the next.
    NoChange {
        step: Step,
        file: Option<PathBuf>,
    },
    /// A difference has one view alone.
    OnlyView(OnlyView),
    /// The line is one of the old text, which no server knows.
    RemovedLine,
    NoComment(NoComment),
    /// So many comments are on the clipboard.
    Copied(usize),
    /// The work has no comment, or none in another place.
    NoComments,
    NotSavedYet,
    /// The file is in the folder `root` of another worktree, and the servers of this window tab do not
    /// know it.
    NeedsOwnTab {
        what: ForServer,
        root: PathBuf,
    },
    MarksInReview,
    /// No change is left. Those of `left` cannot be opened, and are not reviewed.
    AllReviewed {
        files: usize,
        left: Vec<String>,
        has_comments: bool,
    },
    /// The caret is in no function.
    NoFunction {
        is_on_a_change: bool,
    },
    NothingChanged {
        function: MarkedFunction,
        is_on_a_change: bool,
    },
    NothingToUndo,
}

/// What a language server is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForServer {
    Definition,
    Implementations,
    References,
    CallHierarchy,
    CodeActions,
    Completion,
    Formatting,
    Hover,
    Rename,
    Symbols,
}

impl ForServer {
    const fn words(self) -> &'static str {
        match self {
            ForServer::Definition => {
                "Go to definition needs the window tab of this work."
            }
            ForServer::Implementations => {
                "Go to implementation needs the window tab of this work."
            }
            ForServer::References => {
                "Find references needs the window tab of this work."
            }
            ForServer::CallHierarchy => {
                "The call hierarchy needs the window tab of this work."
            }
            ForServer::CodeActions => {
                "Code actions need the window tab of this work."
            }
            ForServer::Completion => "Completion needs the window tab of this work.",
            ForServer::Formatting => "Formatting needs the window tab of this work.",
            ForServer::Hover => "Hover needs the window tab of this work.",
            ForServer::Rename => "Rename needs the window tab of this work.",
            ForServer::Symbols => "Go to symbol needs the window tab of this work.",
        }
    }
}

/// A function by its name, if it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkedFunction(pub Option<String>);

/// "logo.png and 2 more", by the names of the files without their folders.
fn some_of(names: &[String]) -> String {
    let first = names.first().map_or("", |name| name.as_str());
    let first = first.rsplit('/').next().unwrap_or(first);
    match names.len() {
        0 | 1 => first.to_string(),
        all => format!("{first} and {} more", all - 1),
    }
}

impl Why {
    pub fn words(&self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Why::ReadOnly(why) => why.words(),
            Why::NoChange {
                step: Step::Next, ..
            } => "Last change in this file.",
            Why::NoChange {
                step: Step::Previous,
                ..
            } => "First change in this file.",
            Why::OnlyView(why) => why.words(),
            Why::NoComment(why) => why.words(),
            Why::RemovedLine => "Nothing can be found from a removed line.",
            Why::Copied(1) => "Copied 1 comment. Paste it to your agent.",
            Why::Copied(count) => {
                return Cow::Owned(format!(
                    "Copied {count} comments. Paste them to your agent."
                ));
            }
            Why::NoComments => "No comments yet.",
            Why::NeedsOwnTab { what, .. } => what.words(),
            Why::MarksInReview => "Changes are marked while Review is on.",
            Why::AllReviewed { files: 1, left, .. } if left.is_empty() => {
                "The file is reviewed."
            }
            Why::AllReviewed { files, left, .. } if left.is_empty() => {
                return Cow::Owned(format!("All {files} files are reviewed."));
            }
            Why::AllReviewed { left, .. } => {
                let have = if left.len() == 1 { "has" } else { "have" };
                let names = some_of(left);
                return Cow::Owned(format!(
                    "All reviewed but {names}, which {have} no lines to show."
                ));
            }
            Why::NoFunction { .. } => "No function here.",
            Why::NothingChanged { function, .. } => match &function.0 {
                Some(name) => {
                    return Cow::Owned(format!("Nothing has changed in {name}."));
                }
                None => "Nothing has changed in this function.",
            },
            Why::NothingToUndo => "Nothing to undo.",
            Why::NotSavedYet => {
                "Not copied: the comments could not be saved, and have no numbers yet."
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaretNote {
    pub editor_id: EditorId,
    pub why: Why,
}

/// The [`CaretNote`] of a window tab, while there is one.
pub struct CaretNoteView {
    tab: Rc<WindowTabData>,
    size: RwSignal<Size>,
}

impl CaretNoteView {
    pub fn new(tab: Rc<WindowTabData>) -> Self {
        Self {
            size: RwSignal::new(Size::ZERO),
            tab,
        }
    }

    /// Under the caret's row, or over it where the window ends, and the width it can have.
    fn place(&self) -> impl Fn() -> Option<(Point, f64)> + 'static {
        let tab = self.tab.clone();
        let size = self.size;
        move || {
            let note = tab.common.caret_note.get()?;
            let editor = tab.main_split.active_editor.get()?;
            if editor.id() != note.editor_id {
                return None;
            }
            let viewport = editor.viewport().get();
            let offset = editor.cursor().with(|cursor| cursor.offset());
            let (above, below) = editor
                .editor
                .points_of_offset(offset, CursorAffinity::Forward);
            if below.y <= viewport.y0 || above.y >= viewport.y1 {
                return None;
            }
            let origin = editor.window_origin().get()
                - tab.common.window_origin.get().to_vec2();
            let size = size.get();
            let window = tab.layout_rect.get().size();
            let mut place =
                origin + Vec2::new(below.x - viewport.x0, below.y - viewport.y0);
            if place.y + size.height > window.height {
                place.y = origin.y + above.y - viewport.y0 - size.height;
            }
            let end = (origin.x + viewport.width()).min(window.width);
            place.x = place.x.min(end - size.width - 1.0).max(origin.x);
            Some((place, viewport.width()))
        }
    }
}

/// What can be done where a mark cannot be made, or once all are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OfMarks {
    MarkChange,
    NextChange,
    MarkLeft,
    CopyComments,
}

impl OfMarks {
    const ALL: [Self; 4] = [
        Self::MarkChange,
        Self::NextChange,
        Self::MarkLeft,
        Self::CopyComments,
    ];

    fn is_for(self, why: &Why) -> bool {
        match why {
            Why::NoFunction { is_on_a_change }
            | Why::NothingChanged { is_on_a_change, .. } => match self {
                OfMarks::MarkChange => *is_on_a_change,
                OfMarks::NextChange => !is_on_a_change,
                _ => false,
            },
            Why::AllReviewed {
                left, has_comments, ..
            } => match self {
                OfMarks::MarkLeft => !left.is_empty(),
                OfMarks::CopyComments => *has_comments,
                _ => false,
            },
            _ => false,
        }
    }

    fn action(self) -> Action {
        let (name, key) = match self {
            OfMarks::MarkChange => (
                "Mark Change",
                ActionKey::Of(LapceWorkbenchCommand::MarkChange.into()),
            ),
            OfMarks::NextChange => {
                ("Next Change", ActionKey::Of(FocusCommand::NextDiff.into()))
            }
            OfMarks::MarkLeft => ("Mark as Reviewed", ActionKey::None),
            OfMarks::CopyComments => (
                "Copy Comments",
                ActionKey::Of(LapceWorkbenchCommand::CopyComments.into()),
            ),
        };
        Action {
            name: name.to_string(),
            key,
        }
    }

    fn run(self, tab: &WindowTabData, why: Why) {
        tab.leave_caret_note();
        match (self, why) {
            (OfMarks::MarkChange, _) => tab.review.mark_change(),
            (OfMarks::NextChange, _) => {
                if let Some(editor) = tab.main_split.key_editor() {
                    editor.go_to_change(Step::Next);
                }
            }
            (OfMarks::MarkLeft, Why::AllReviewed { left, .. }) => {
                tab.review.mark_files(&left);
            }
            (OfMarks::MarkLeft, _) => {}
            (OfMarks::CopyComments, _) => tab.review.copy_comments(false),
        }
    }
}

impl CaretNoteView {
    fn of_marks(tab: &Rc<WindowTabData>) -> Vec<AnyView> {
        let note = tab.common.caret_note;
        let button = |of: OfMarks| {
            let run_tab = tab.clone();
            ActionButton::new(&tab.common, move || {
                let is_for = note.with(|note| {
                    note.as_ref().is_some_and(|note| of.is_for(&note.why))
                });
                is_for.then(|| of.action())
            })
            .on_press(move || {
                if let Some(note) = note.get_untracked() {
                    of.run(&run_tab, note.why);
                }
            })
            .into_view()
            .into_any()
        };
        OfMarks::ALL.map(button).into()
    }
}

impl IntoView for CaretNoteView {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Self::Intermediate {
        let place = self.place();
        let width = self.place();
        let Self { tab, size } = self;
        let rect_in_window = tab.common.caret_note_rect;
        let config = tab.common.config;
        let note = tab.common.caret_note;
        let words = Label::new(move || {
            note.get().map(|note| note.why.words()).unwrap_or_default()
        })
        .style(move |s| {
            // A share of the note's width in its place leaves the note one line high.
            let width = width().map_or(0.0, |(_, width)| width - AROUND_WORDS);
            wrapped(s)
                .max_width(width.max(0.0))
                .line_height(1.4)
                .selectable(false)
        });
        let comment = {
            let tab = tab.clone();
            let reviewing = tab.common.reviewing;
            ActionButton::new(&tab.clone().common, move || {
                let why = note.get()?.why;
                let can_comment = match why {
                    Why::ReadOnly(why) => why == ReadOnly::InReview,
                    Why::NoComments => reviewing.with(Option::is_some),
                    _ => false,
                };
                can_comment.then(|| Action {
                    name: "Comment".to_string(),
                    key: ActionKey::Of(LapceWorkbenchCommand::Comment.into()),
                })
            })
            .on_press(move || {
                tab.leave_caret_note();
                tab.comment();
            })
        };
        let turn_off = {
            let tab = tab.clone();
            ActionButton::new(&tab.clone().common, move || {
                let is_in_review =
                    note.get()?.why == Why::ReadOnly(ReadOnly::InReview);
                is_in_review.then(|| Action {
                    name: "Turn Off".to_string(),
                    key: ActionKey::Of(LapceWorkbenchCommand::ToggleReview.into()),
                })
            })
            .on_press(move || tab.turn_review_off(false))
        };
        let open_file = {
            let tab = tab.clone();
            ActionButton::new(&tab.clone().common, move || {
                let is_in_one_column =
                    note.get()?.why == Why::ReadOnly(ReadOnly::OneColumn);
                is_in_one_column.then(|| Action {
                    name: "Open File".to_string(),
                    key: ActionKey::None,
                })
            })
            .on_press(move || {
                tab.leave_caret_note();
                tab.main_split.open_active_as_file();
            })
        };
        let own_tab = {
            let tab = tab.clone();
            ActionButton::new(&tab.clone().common, move || {
                let needs_it = note.with(|note| {
                    matches!(note.as_ref()?.why, Why::NeedsOwnTab { .. })
                        .then_some(())
                });
                needs_it.map(|()| Action {
                    name: "Open in New Window Tab".to_string(),
                    key: ActionKey::None,
                })
            })
            .on_press(move || {
                let note = tab.common.caret_note.get_untracked();
                if let Some(Why::NeedsOwnTab { root, .. }) =
                    note.map(|note| note.why)
                {
                    tab.leave_caret_note();
                    tab.go_to_window_tab_of(root);
                }
            })
        };
        let of_marks = Self::of_marks(&tab);
        let go_on = ActionButton::new(&tab.clone().common, move || {
            let Why::NoChange { step, file } = note.get()?.why else {
                return None;
            };
            let name = file?.file_name()?.to_string_lossy().into_owned();
            Some(Action {
                name: format!("Go to {name}"),
                key: ActionKey::Of(match step {
                    Step::Next => FocusCommand::NextDiff.into(),
                    Step::Previous => FocusCommand::PreviousDiff.into(),
                }),
            })
        })
        .on_press(move || {
            let note = tab.common.caret_note.get_untracked();
            if let Some(Why::NoChange { step, .. }) = note.map(|note| note.why) {
                tab.leave_caret_note();
                tab.go_to_change_beside(step);
            }
        });
        Stack::new()
            .children((words, comment, turn_off, open_file, own_tab, go_on))
            .children(of_marks)
            .on_event_stop(listener::LayoutChanged, move |_, event| {
                size.set(event.new_box.size());
            })
            .on_event_stop(listener::VisualChanged, move |_, event| {
                rect_in_window.set(event.new_visual_aabb);
            })
            .on_event_stop(listener::PointerMove, |_, _| {})
            .on_event_stop(listener::PointerDown, |_, _| {})
            .semantics(|node| node.set_live(Live::Polite))
            .style(move |s| {
                let Some((place, width)) = place() else {
                    return s.hide();
                };
                let config = config.get();
                s.absolute()
                    .margin_left(place.x)
                    .margin_top(place.y)
                    .max_width(width)
                    .items_center()
                    .flex_wrap(FlexWrap::Wrap)
                    .gap(8.0)
                    .padding(PADDING)
                    .padding_left(PADDING_LEFT)
                    .border(BORDER)
                    .border_radius(6.0)
                    .border_color(config.color(LapceColor::LAPCE_BORDER))
                    .color(config.color(LapceColor::PANEL_FOREGROUND))
                    .background(config.color(LapceColor::HOVER_BACKGROUND))
            })
            .debug_name("Caret Note Layer")
    }
}
