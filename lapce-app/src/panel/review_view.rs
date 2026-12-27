use std::{
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use floem::{
    IntoView, ParentView,
    accesskit::Role,
    event::listener,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    style::CursorStyle,
    views::{Decorators, Label, Scroll, Stack, Svg, VirtualStack, VirtualVector},
};
use lapce_rpc::source_control::{
    ChangedLines, FileDiff, FileDiffKind, Review, ReviewBase, ReviewError,
    ReviewFile,
};

use super::kind::PanelKind;
use crate::{
    alert::wrapped,
    command::LapceWorkbenchCommand,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    listener::Listener,
    review::{ReviewAnswer, ReviewData, UNCOMMITTED},
    window_tab::{Focus, WindowTabData},
};

type Config = ReadSignal<Arc<LapceConfig>>;

/// The files that differ from a base, and what the base is.
pub struct ReviewPanel {
    review: ReviewData,
    workspace: Option<PathBuf>,
    focus: RwSignal<Focus>,
    command: Listener<LapceWorkbenchCommand>,
    line_height: Memo<f64>,
    config: Config,
}

impl ReviewPanel {
    pub fn new(window_tab_data: &WindowTabData) -> Self {
        let common = &window_tab_data.common;
        Self {
            review: window_tab_data.review.clone(),
            workspace: common.workspace.path.clone(),
            focus: common.focus,
            command: common.workbench_command,
            line_height: common.ui_line_height,
            config: common.config,
        }
    }
}

impl IntoView for ReviewPanel {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            review,
            workspace,
            focus,
            command,
            line_height,
            config,
        } = self;
        let head = ReviewHead::new(review.clone(), config).on_choose(move || {
            command.send(LapceWorkbenchCommand::ReviewChooseBase)
        });
        let in_place_of_list = {
            let review = review.clone();
            let is_folder_open = workspace.is_some();
            Memo::new(move |_| {
                in_place_of_list(is_folder_open, review.review().as_ref())
            })
        };
        let message = Label::new(move || in_place_of_list.get().unwrap_or_default())
            .style(move |s| {
                wrapped(s)
                    .line_height(1.4)
                    .padding(10.0)
                    .width_full()
                    .color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                    .apply_if(in_place_of_list.with(Option::is_none), |s| s.hide())
            });
        let active = review.active_file();
        let row = {
            let review = review.clone();
            move |file: ReviewFile| {
                let review = review.clone();
                let path = file.diff.path().clone();
                let opened = file.clone();
                ReviewRow::new(file, config)
                    .workspace(workspace.as_deref())
                    .selected(move || {
                        active.with(|active| active.as_ref() == Some(&path))
                    })
                    .on_open(move || review.open(&opened))
                    .into_view()
                    .style(move |s| s.height(line_height.get() as f32))
            }
        };
        let files = {
            let review = review.clone();
            move || Files(review.review().and_then(Result::ok))
        };
        let list = VirtualStack::full(files, key_of, row)
            .item_size_fixed(move || line_height.get())
            .scroll_to_item(move || review.active_index())
            .style(|s| s.flex_col().width_full());
        let list = Scroll::new(list)
            .semantics(|node| {
                node.set_role(Role::ListBox);
                node.set_label("Changed files");
            })
            .style(|s| s.overflow_x(floem::taffy::Overflow::Hidden))
            .style(|s| s.absolute().size_full());
        let list = Stack::new().children(list).style(move |s| {
            s.width_full()
                .flex_grow(1.0f32)
                .flex_basis(0.0)
                .apply_if(in_place_of_list.with(Option::is_some), |s| s.hide())
        });
        Stack::new()
            .children((head, message, list))
            .on_event_stop(listener::PointerDown, move |_, _| {
                let here = Focus::Panel(PanelKind::Review);
                if focus.get_untracked() != here {
                    focus.set(here);
                }
            })
            .style(|s| s.flex_col().size_full())
            .debug_name("Review Panel")
    }
}

/// A row is made again when its key is another.
fn key_of(file: &ReviewFile) -> (FileDiff, Option<(usize, usize)>, [bool; 2]) {
    let lines = file.lines.map(|lines| (lines.added, lines.removed));
    let is = [file.is_repository, file.is_left_out];
    (file.diff.clone(), lines, is)
}

struct Files(Option<Arc<Review>>);

impl VirtualVector<ReviewFile> for Files {
    fn total_len(&self) -> usize {
        self.0.as_ref().map_or(0, |review| review.files.len())
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = ReviewFile> {
        let files = self.0.as_ref().and_then(|review| review.files.get(range));
        files.unwrap_or_default().to_vec().into_iter()
    }
}

/// What the panel says where there is no list.
fn in_place_of_list(
    is_folder_open: bool,
    answer: Option<&ReviewAnswer>,
) -> Option<String> {
    if !is_folder_open {
        return Some("No folder is open.".to_string());
    }
    let Some(answer) = answer else {
        return Some("Looking at the changes.".to_string());
    };
    match answer {
        Ok(review) if !review.files.is_empty() => None,
        Ok(review) if review.base == UNCOMMITTED => {
            Some("There are no uncommitted changes.".to_string())
        }
        Ok(review) => {
            Some(format!("No changes since {}.", short_name(&review.base)))
        }
        Err(ReviewError::NoRepository) => {
            Some("This folder is in no git repository.".to_string())
        }
        Err(ReviewError::UnknownBase(name)) => {
            let name = short_name(name);
            Some(format!("There is no branch or tag \"{name}\"."))
        }
        Err(ReviewError::Git(why)) => Some(format!("git can't compare: {why}")),
    }
}

/// The base, which is a button to choose another, and what the files come to.
struct ReviewHead {
    review: ReviewData,
    config: Config,
    on_choose: Box<dyn Fn()>,
}

impl ReviewHead {
    fn new(review: ReviewData, config: Config) -> Self {
        Self {
            review,
            config,
            on_choose: Box::new(|| {}),
        }
    }

    fn on_choose(mut self, on_choose: impl Fn() + 'static) -> Self {
        self.on_choose = Box::new(on_choose);
        self
    }
}

impl IntoView for ReviewHead {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            review,
            config,
            on_choose,
        } = self;
        let base = {
            let review = review.clone();
            Memo::new(move |_| {
                let answer = review.review();
                base_name(&review.choice(), answer.as_ref())
            })
        };
        let found = Memo::new(move |_| {
            let review = review.review()?.ok()?;
            Some((summary(&review), total(&review.files), !review.is_related))
        });
        let dim = move || config.get().color(LapceColor::PANEL_FOREGROUND_DIM);
        let button = Stack::new()
            .children((
                Label::new("Compare with:").style(move |s| {
                    s.color(dim()).margin_right(6.0).flex_shrink(0.0f32)
                }),
                Label::new(move || base.get())
                    .style(|s| s.min_width(0.0).text_ellipsis()),
                Svg::new(move || config.get().ui_svg(LapceIcons::DROPDOWN_ARROW))
                    .style(move |s| {
                        let config = config.get();
                        let size = config.ui.icon_size() as f32;
                        s.size(size, size)
                            .margin_left(4.0)
                            .flex_shrink(0.0f32)
                            .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
                    }),
            ))
            .on_event_stop(listener::Click, move |_, _| on_choose())
            .semantics(move |node| {
                node.set_role(Role::Button);
                node.set_label("Compare with");
                node.set_value(base.get());
            })
            .style(move |s| {
                let hovered =
                    config.get().color(LapceColor::PANEL_HOVERED_BACKGROUND);
                s.items_center()
                    .width_full()
                    .padding_horiz(10.0)
                    .padding_vert(6.0)
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(hovered))
            });
        let summary = Stack::new()
            .children((
                Label::new(move || {
                    found
                        .with(|found| found.as_ref().map(|(text, ..)| text.clone()))
                        .unwrap_or_default()
                })
                .style(move |s| {
                    s.color(dim())
                        .min_width(0.0)
                        .flex_grow(1.0f32)
                        .text_ellipsis()
                }),
                Counts::new(
                    move || found.with(|found| found.as_ref().map(|(_, t, _)| *t)),
                    config,
                ),
            ))
            .style(move |s| {
                s.width_full()
                    .items_center()
                    .padding_horiz(10.0)
                    .padding_top(2.0)
                    .padding_bottom(6.0)
                    .selectable(false)
                    .apply_if(found.with(Option::is_none), |s| s.hide())
            });
        let unrelated = Label::new(move || {
            let base = base.get();
            format!("{base} and this branch have no commit in common. It is compared as it stands.")
        })
        .style(move |s| {
            let is_related =
                found.with(|found| !matches!(found, Some((_, _, true))));
            wrapped(s)
                .line_height(1.4)
                .width_full()
                .padding_horiz(10.0)
                .padding_bottom(6.0)
                .color(config.get().color(LapceColor::LAPCE_WARN))
                .apply_if(is_related, |s| s.hide())
        });
        Stack::new()
            .children((button, summary, unrelated))
            .style(move |s| {
                s.flex_col()
                    .width_full()
                    .flex_shrink(0.0f32)
                    .border_bottom(1.0)
                    .border_color(config.get().color(LapceColor::LAPCE_BORDER))
            })
    }
}

fn base_name(choice: &ReviewBase, answer: Option<&ReviewAnswer>) -> String {
    let name = match (choice, answer) {
        (ReviewBase::Named(name), _) => name,
        (ReviewBase::Automatic, Some(Ok(review))) => &review.base,
        (ReviewBase::Automatic, _) => "Automatic",
    };
    match name {
        UNCOMMITTED => "Uncommitted changes".to_string(),
        name => short_name(name).to_string(),
    }
}

fn short_name(name: &str) -> &str {
    ["refs/heads/", "refs/remotes/", "refs/tags/"]
        .iter()
        .find_map(|kind| name.strip_prefix(kind))
        .unwrap_or(name)
}

fn summary(review: &Review) -> String {
    let files = match review.files.len() {
        1 => "1 file".to_string(),
        files => format!("{files} files"),
    };
    match &review.commit {
        Some(commit) => {
            format!("since {} - {files}", commit.get(..7).unwrap_or(commit))
        }
        None => files,
    }
}

fn total(files: &[ReviewFile]) -> ChangedLines {
    let lines = files.iter().filter_map(|file| file.lines);
    lines.fold(
        ChangedLines {
            added: 0,
            removed: 0,
        },
        |all, lines| ChangedLines {
            added: all.added + lines.added,
            removed: all.removed + lines.removed,
        },
    )
}

/// The lines that were added and removed, which are never cut short. A side without any is left
/// out.
struct Counts {
    lines: Rc<dyn Fn() -> Option<ChangedLines>>,
    config: Config,
}

impl Counts {
    fn new(
        lines: impl Fn() -> Option<ChangedLines> + 'static,
        config: Config,
    ) -> Self {
        let lines = Rc::new(lines);
        Self { lines, config }
    }
}

impl IntoView for Counts {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self { lines, config } = self;
        let part = move |sign: char, of: fn(ChangedLines) -> usize, color| {
            let count = move || lines().map(of).filter(|count| *count > 0);
            let shown = count.clone();
            Label::new(move || match count() {
                Some(count) => format!("{sign}{count}"),
                None => String::new(),
            })
            .style(move |s| {
                s.margin_left(6.0)
                    .flex_shrink(0.0f32)
                    .color(config.get().color(color))
                    .selectable(false)
                    .apply_if(shown().is_none(), |s| s.hide())
            })
        };
        Stack::new()
            .children((
                part.clone()('+', |l| l.added, LapceColor::SOURCE_CONTROL_ADDED),
                part('-', |l| l.removed, LapceColor::SOURCE_CONTROL_REMOVED),
            ))
            .style(|s| s.flex_shrink(0.0f32))
    }
}

/// One file: what became of it, its name and folder, and its lines.
struct ReviewRow {
    file: ReviewFile,
    workspace: Option<PathBuf>,
    selected: Rc<dyn Fn() -> bool>,
    on_open: Box<dyn Fn()>,
    config: Config,
}

impl ReviewRow {
    fn new(file: ReviewFile, config: Config) -> Self {
        Self {
            file,
            workspace: None,
            selected: Rc::new(|| false),
            on_open: Box::new(|| {}),
            config,
        }
    }

    /// The folder that its paths are shown from.
    fn workspace(mut self, workspace: Option<&Path>) -> Self {
        self.workspace = workspace.map(Path::to_path_buf);
        self
    }

    fn selected(mut self, selected: impl Fn() -> bool + 'static) -> Self {
        self.selected = Rc::new(selected);
        self
    }

    fn on_open(mut self, on_open: impl Fn() + 'static) -> Self {
        self.on_open = Box::new(on_open);
        self
    }

    fn shown<'a>(&self, path: &'a Path) -> &'a Path {
        let workspace = self.workspace.as_deref();
        workspace
            .and_then(|workspace| path.strip_prefix(workspace).ok())
            .unwrap_or(path)
    }

    /// The folder, or what a renamed file was: its name, with the folder if that is another.
    fn beside_name(&self) -> String {
        let path = self.file.diff.path();
        let folder = self.shown(path).parent().unwrap_or("".as_ref());
        match &self.file.diff {
            FileDiff::Renamed { old, .. } => {
                let old = match old.file_name() {
                    Some(name) if old.parent() == path.parent() => name.as_ref(),
                    _ => self.shown(old),
                };
                format!("was {}", old.display())
            }
            _ => folder.display().to_string(),
        }
    }
}

impl IntoView for ReviewRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let config = self.config;
        let path = self.file.diff.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = name.into_owned();
        let beside_name = self.beside_name();
        let opens = !self.file.is_repository;
        let (mark, kind, color) = match self.file.diff.kind() {
            FileDiffKind::Modified => {
                ("M", "modified", LapceColor::SOURCE_CONTROL_MODIFIED)
            }
            FileDiffKind::Added => ("A", "added", LapceColor::SOURCE_CONTROL_ADDED),
            FileDiffKind::Deleted => {
                ("D", "deleted", LapceColor::SOURCE_CONTROL_REMOVED)
            }
            FileDiffKind::Renamed => {
                ("R", "renamed", LapceColor::SOURCE_CONTROL_MODIFIED)
            }
        };
        let lines = self.file.lines;
        let description = {
            let kind = if opens {
                kind
            } else {
                "a repository of its own"
            };
            let lines = lines.map(|lines| {
                format!(", {} added, {} removed", lines.added, lines.removed)
            });
            let beside_name = match beside_name.as_str() {
                "" => String::new(),
                name => format!(", {name}"),
            };
            format!("{kind}{beside_name}{}", lines.unwrap_or_default())
        };
        let Self {
            selected, on_open, ..
        } = self;
        let is_selected = selected.clone();
        Stack::new()
            .children((
                Label::new(mark).style(move |s| {
                    s.width(16.0)
                        .flex_shrink(0.0f32)
                        .color(config.get().color(color))
                }),
                Label::new(name.clone()).style(|s| s.min_width(0.0).text_ellipsis()),
                Label::new(beside_name).style(move |s| {
                    s.margin_left(6.0)
                        .min_width(0.0)
                        .flex_grow(1.0f32)
                        .flex_basis(0.0)
                        .text_ellipsis()
                        .color(config.get().color(LapceColor::PANEL_FOREGROUND_DIM))
                }),
                Counts::new(move || lines, config),
            ))
            .on_event_stop(listener::Click, move |_, _| on_open())
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_label(name.clone());
                node.set_description(description.clone());
                node.set_selected(selected());
            })
            .style(move |s| {
                let config = config.get();
                s.width_full()
                    .items_center()
                    .padding_horiz(10.0)
                    .selectable(false)
                    .apply_if(is_selected(), |s| {
                        s.background(
                            config.color(LapceColor::PANEL_CURRENT_BACKGROUND),
                        )
                    })
                    .apply_if(opens, |s| {
                        s.cursor(CursorStyle::Pointer).hover(|s| {
                            s.background(
                                config.color(LapceColor::PANEL_HOVERED_BACKGROUND),
                            )
                        })
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lapce_rpc::source_control::{Review, ReviewError};

    use super::in_place_of_list;

    #[test]
    fn it_says_no_changes_only_once_there_is_an_answer() {
        let says = |answer| in_place_of_list(true, answer).unwrap();
        assert_eq!(says(None), "Looking at the changes.");
        let review = Review {
            base: "refs/heads/main".to_string(),
            commit: None,
            is_related: true,
            files: Vec::new(),
        };
        let answer = Ok(Arc::new(review));
        assert_eq!(says(Some(&answer)), "No changes since main.");
        let failed = Err(ReviewError::Git("it is locked".to_string()));
        assert_eq!(says(Some(&failed)), "git can't compare: it is locked");
        for answer in [None, Some(&answer)] {
            let says = in_place_of_list(false, answer).unwrap();
            assert_eq!(says, "No folder is open.");
        }
    }
}
