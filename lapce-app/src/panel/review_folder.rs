//! The row of a folder in the list of changed files.

use std::{path::PathBuf, rc::Rc, sync::Arc};

use floem::{
    IntoView, ParentView,
    accesskit::Role,
    event::listener,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalWith},
    style::{CursorStyle, Style},
    views::{Decorators, Empty, Label, Stack, Svg},
};
use lapce_rpc::source_control::ChangedLines;

use super::review_view::{
    CommentsOfFile, Counts, PADDING, RowParts, RowWidths, beside_width,
    counts_width, files_of, text_width,
};
use crate::{
    app::tooltip_label,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    review::{
        ReviewData,
        comment_list::bar_of_keys,
        file_tree::{Folder, FolderSum, RowKey},
        mark::Reviewed,
        mark_boxes::{RowMark, words},
    },
};

/// How much deeper the rows in a folder stand.
pub(super) const DEEPER: f64 = 10.0;

/// "3 files, 29 added, 3 removed, reviewed in part, 1 comment".
fn description(sum: &FolderSum) -> String {
    let mut said = files_of(sum.all.files);
    if sum.added + sum.removed > 0 {
        said += &format!(", {} added, {} removed", sum.added, sum.removed);
    }
    match sum.all.state() {
        Reviewed::None => {}
        reviewed => said += &format!(", {}", words(reviewed)),
    }
    match sum.comments {
        0 => {}
        1 => said += ", 1 comment",
        comments => said += &format!(", {comments} comments"),
    }
    said
}

/// Closed it shows at its end what its files come to, each under that of the files.
pub(super) struct FolderRow {
    pub review: ReviewData,
    pub folder: Rc<Folder>,
    pub workspace: Option<PathBuf>,
    pub panel_width: RwSignal<f64>,
    pub has_keys: Memo<bool>,
    pub config: ReadSignal<Arc<LapceConfig>>,
}

impl IntoView for FolderRow {
    type V = Stack;
    type Intermediate = Stack;

    fn into_intermediate(self) -> Stack {
        let Self {
            review,
            folder,
            workspace,
            panel_width,
            has_keys,
            config,
        } = self;
        let key = RowKey::Folder(folder.path.clone());
        let place = {
            let (review, key) = (review.clone(), key.clone());
            Memo::new(move |_| review.rows().place(&key))
        };
        let is_open = Memo::new(move |_| {
            place.with(|place| place.as_ref().and_then(|place| place.is_open))
        });
        let level = Memo::new(move |_| {
            place.with(|place| place.as_ref().map_or(0, |place| place.level))
        });
        let sum = {
            let (review, path) = (review.clone(), folder.path.clone());
            Memo::new(move |_| review.rows().sum(&path))
        };
        // Open, its files tell it themselves.
        let at_end = Memo::new(move |_| match is_open.get() {
            Some(false) => sum.get(),
            _ => FolderSum::default(),
        });
        let reviewed = Memo::new(move |_| at_end.get().all.state());
        let comments = Memo::new(move |_| at_end.get().comments);
        let lines = Memo::new(move |_| {
            let FolderSum { added, removed, .. } = at_end.get();
            let is_left = reviewed.get() != Reviewed::All;
            is_left.then_some(ChangedLines { added, removed })
        });
        let indent = move || level.get() as f64 * DEEPER;
        let name = folder.name.clone();
        let has_counts = {
            let name = name.clone();
            Memo::new(move |_| {
                let config = config.get();
                let width = |text: &str| text_width(text, &config);
                let widths = RowWidths::of_a_name(
                    config.ui.icon_size() as f64,
                    width(&name),
                    lines.get().map_or(0.0, |of| counts_width(&of, width)),
                );
                let beside = beside_width(comments.get(), reviewed.get(), &config);
                let beside = beside + indent();
                RowParts::that_fit(&widths, beside, panel_width.get()).counts
            })
        };
        let icon = move |s: Style| {
            let config = config.get();
            let size = config.ui.icon_size() as f32;
            s.size(size, size)
                .flex_shrink(0.0f32)
                .color(config.color(LapceColor::LAPCE_ICON_ACTIVE))
        };
        let chevron = Svg::new(move || {
            config.get().ui_svg(match is_open.get() {
                Some(false) => LapceIcons::ITEM_CLOSED,
                _ => LapceIcons::ITEM_OPENED,
            })
        });
        let whole_path = {
            let shown = workspace.as_deref();
            let shown =
                shown.and_then(|workspace| folder.path.strip_prefix(workspace).ok());
            let shown = shown.filter(|path| !path.as_os_str().is_empty());
            shown.unwrap_or(&folder.path).display().to_string()
        };
        let name_label =
            Label::new(name.clone()).style(|s| s.width_full().text_ellipsis());
        let name_label = tooltip_label(config, name_label, move || {
            let sum = sum.get_untracked();
            let is_told = is_open.get_untracked() == Some(true)
                || has_counts.get_untracked()
                || sum.added + sum.removed == 0;
            match is_told {
                true => whole_path.clone(),
                false => format!(
                    "{whole_path}, {} added, {} removed",
                    sum.added, sum.removed
                ),
            }
        })
        .style(move |s| {
            let config = config.get();
            let is_done = sum.get().all.state() == Reviewed::All;
            s.min_width(0.0)
                .flex_grow(1.0f32)
                .flex_basis(0.0)
                .color(config.color(match is_done {
                    true => LapceColor::PANEL_FOREGROUND_DIM,
                    false => LapceColor::PANEL_FOREGROUND,
                }))
        });
        let on_comments = {
            let (review, path) = (review.clone(), folder.path.clone());
            Rc::new(move || review.go_to_next_comment_in_folder(&path))
        };
        Stack::new()
            .children((
                bar_of_keys(move || has_keys.get(), config),
                chevron
                    .style(icon)
                    .style(|s| s.margin_right(RowParts::AFTER_ICON)),
                name_label,
                CommentsOfFile {
                    count: comments,
                    on_press: on_comments,
                    config,
                },
                Counts::new(
                    move || lines.get().filter(|_| has_counts.get()),
                    config,
                ),
                RowMark::new(reviewed, config)
                    .into_view()
                    .style(|s| s.margin_left(RowParts::BEFORE_SIGN)),
                // Files have the sign of what became of them there.
                Empty::new()
                    .style(icon)
                    .style(|s| s.margin_left(RowParts::BEFORE_SIGN)),
            ))
            .on_event_stop(listener::Click, move |_, _| review.turn_folder(&key))
            // The second click of two has closed or opened it already.
            .on_event_stop(listener::DoubleClick, |_, _| {})
            .semantics(move |node| {
                node.set_role(Role::TreeItem);
                node.set_label(name.clone());
                node.set_description(description(&sum.get()));
                if let Some(place) = place.get() {
                    node.set_level(place.level);
                    node.set_position_in_set(place.place);
                    node.set_size_of_set(place.siblings);
                    node.set_expanded(place.is_open == Some(true));
                }
            })
            .style(move |s| {
                let hovered =
                    config.get().color(LapceColor::PANEL_HOVERED_BACKGROUND);
                s.width_full()
                    .items_center()
                    .padding_right(PADDING)
                    .padding_left(PADDING + indent())
                    .selectable(false)
                    .cursor(CursorStyle::Pointer)
                    .hover(|s| s.background(hovered))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::reviewed::AllReviewed;

    #[test]
    fn a_folder_says_what_its_files_come_to() {
        let sum =
            |files, lines: [usize; 2], marks: [usize; 2], comments| FolderSum {
                added: lines[0],
                removed: lines[1],
                comments,
                all: AllReviewed {
                    files,
                    reviewed: marks[0],
                    in_part: marks[1],
                },
                unknown: 0,
            };
        for (sum, said) in [
            (
                sum(3, [29, 3], [1, 0], 1),
                "3 files, 29 added, 3 removed, reviewed in part, 1 comment",
            ),
            (sum(1, [0, 0], [0, 0], 0), "1 file"),
            (
                sum(2, [0, 4], [2, 0], 12),
                "2 files, 0 added, 4 removed, reviewed, 12 comments",
            ),
        ] {
            assert_eq!(description(&sum), said);
        }
    }
}
