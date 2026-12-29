//! What is done with the comments of the work all together: they are gone through and copied.

use std::{cell::Cell, path::Path, rc::Rc, time::Duration};

use floem::reactive::Scope;
use floem::{
    Clipboard, Timer,
    reactive::{Effect, SignalGet, SignalUpdate, SignalWith},
};

use super::{
    ReviewData,
    copied_text::text_to_copy,
    listed::{ListedComment, ListedComments},
};
use crate::{
    caret_note::Why,
    db::LapceDb,
    editor::{
        diff_rows::Side,
        location::{EditorLocation, EditorPosition},
    },
    main_split::dispose_after_update,
    panel::kind::PanelKind,
    window_tab::Focus,
};

/// How long the disk has for the numbers of new comments, and the texts to come.
const WAIT: Duration = Duration::from_secs(5);

/// How long the button says that it has copied.
const SAYS_COPIED: Duration = Duration::from_secs(2);

impl ReviewData {
    /// The comments in their order while the panel is in sight, tracked.
    pub fn listed(&self) -> Option<ListedComments> {
        self.listed.get()
    }

    /// Has the list of comments be there while `is_in_sight`, which is tracked.
    pub fn list_comments(
        &self,
        cx: Scope,
        is_in_sight: impl Fn() -> bool + 'static,
    ) {
        let review = self.clone();
        let is_wanted = cx.create_memo(move |_| is_in_sight());
        cx.create_effect(move |before: Option<Option<Scope>>| {
            let now = is_wanted.get().then(|| cx.create_child());
            let listed = now.map(|scope| {
                Effect::untrack(|| ListedComments::new(scope, review.clone()))
            });
            review.listed.set(listed);
            if let Some(before) = before.flatten() {
                dispose_after_update(before);
            }
            now
        });
    }

    /// Tracked. It is so in all windows opened from now on.
    pub fn is_comment_list_open(&self) -> bool {
        self.is_list_open.get()
    }

    pub fn open_comment_list(&self, is_open: bool) {
        if self.is_list_open.get_untracked() != is_open {
            self.is_list_open.set(is_open);
            LapceDb::global().save_comment_list(is_open);
        }
    }

    /// Whether they were copied just now, tracked.
    pub fn has_just_copied(&self) -> bool {
        self.has_copied.with(|copied| *copied > 0)
    }

    /// Runs `then` once what `is_known` asks for is known of the comments, or without that after a
    /// while.
    fn once_listed(
        &self,
        is_known: fn(&ListedComments) -> bool,
        then: impl FnOnce(&ListedComments, bool) + 'static,
    ) {
        if let Some(listed) = self.listed.get_untracked()
            && Effect::untrack(|| is_known(&listed))
        {
            return then(&listed, true);
        }
        // Its own: the panel can go out of sight till then.
        let scope = self.main_split.scope.create_child();
        let listed = ListedComments::new(scope, self.clone());
        let then = Rc::new(Cell::new(Some(then)));
        let end = {
            let (listed, then) = (listed.clone(), then.clone());
            move |is_settled: bool| {
                if let Some(then) = then.take() {
                    Effect::untrack(|| then(&listed, is_settled));
                    dispose_after_update(scope);
                }
            }
        };
        let ends = end.clone();
        scope.create_effect(move |_| {
            if is_known(&listed) {
                ends(true);
            }
        });
        let is_there = scope.create_rw_signal(());
        Timer::after(WAIT, move || {
            // The window can be closed by then.
            if is_there.try_with_untracked(|is_there| is_there.is_some()) {
                end(false);
            }
        });
    }

    /// Puts those that are new since they were last copied on the clipboard, or all of them if none
    /// is or `takes_all`.
    pub fn copy_comments(&self, takes_all: bool) {
        self.commented.close();
        if let Some(comments) = self.commented.comments.get_untracked() {
            // Its number comes from there.
            comments.write();
        }
        let review = self.clone();
        self.once_listed(ListedComments::is_settled, move |listed, is_settled| {
            review.copy(listed, is_settled, takes_all)
        });
    }

    fn copy(&self, listed: &ListedComments, is_settled: bool, takes_all: bool) {
        let all = listed.listed().get_untracked();
        let ids = |is_wanted: &dyn Fn(&ListedComment) -> bool| {
            let wanted = all.iter().filter(|of| is_wanted(of));
            wanted.map(|of| of.id.clone()).collect::<Vec<_>>()
        };
        let mut wanted = ids(&|of| takes_all || listed.is_new(&of.id));
        if wanted.is_empty() {
            wanted = ids(&|_| true);
        }
        let (heading, to_copy) = listed.to_copy(&wanted);
        if wanted.is_empty() {
            return self.tell(Why::NoComments);
        }
        // One without a number would be left out, and nobody would know.
        if !is_settled && to_copy.len() < wanted.len() {
            return self.tell(Why::NotSavedYet);
        }
        if let Err(err) = Clipboard::set_contents(text_to_copy(&heading, &to_copy)) {
            let message = format!("The comments could not be copied: {err:?}");
            return self.main_split.common.show_error("Copy Comments", message);
        }
        for id in &wanted {
            self.commented.change(id, |comment| comment.set_copied());
        }
        self.has_copied.update(|copied| *copied += 1);
        let has_copied = self.has_copied;
        Timer::after(SAYS_COPIED, move || {
            has_copied.try_update(|copied| *copied -= 1);
        });
        self.tell(Why::Copied(wanted.len()));
    }

    /// Says it under the caret of the editor that has the keys, if one has them.
    fn tell(&self, why: Why) {
        let has_keys =
            self.main_split.common.focus.get_untracked() == Focus::Workbench;
        if let Some(editor) = self.main_split.key_editor().filter(|_| has_keys) {
            editor.show_note(why);
        }
    }

    /// Goes to the next comment after the caret in all files, and after the last one to the first.
    /// It passes over those whose file is gone.
    pub fn go_to_next_comment(&self) {
        let review = self.clone();
        let common = &self.main_split.common;
        // The next press would type into the text.
        let stays = common.has_review_focus() && !common.is_reviewing_untracked();
        let focus = common.focus;
        self.once_listed(ListedComments::is_found, move |listed, _| {
            let all = listed.listed().get_untracked();
            let at = review.place_of_caret();
            let mut there = all.iter().filter(|of| !of.is_file_gone);
            let next = match &at {
                Some((file, is_old, line)) => {
                    let is_after = |of: &&ListedComment| {
                        of.order() > review.order(file, *is_old, *line)
                    };
                    there.clone().find(is_after)
                }
                None => None,
            };
            match next.or_else(|| there.next()).or(all.first()) {
                Some(next) => {
                    review.go_to_comment(next);
                    if stays {
                        focus.set(Focus::Panel(PanelKind::Review));
                    }
                }
                None => review.tell(Why::NoComments),
            }
        });
    }

    /// Goes to the next comment in one file of the list, or to its first one.
    pub fn go_to_next_comment_in(&self, file: &Path) {
        let listed = self.listed.get_untracked();
        let name = Effect::untrack(|| self.name_of(file));
        let (Some(listed), Some(file)) = (listed, name) else {
            return;
        };
        let at = self.place_of_caret().filter(|(of, ..)| *of == file);
        let of_file = |of: &&ListedComment| of.file == file;
        listed.listed().with_untracked(|all| {
            let next = at.and_then(|(file, is_old, line)| {
                let is_after = |of: &&ListedComment| {
                    of.order() > self.order(&file, is_old, line)
                };
                all.iter().filter(of_file).find(is_after)
            });
            if let Some(next) = next.or_else(|| all.iter().find(of_file)) {
                self.go_to_comment(next);
            }
        });
    }

    /// How many comments a file has while they are listed, tracked.
    pub fn comments_in(&self, file: &Path) -> usize {
        let count = || {
            let file = self.name_of(file)?;
            let listed = self.listed.get()?.listed();
            Some(listed.with(|all| all.iter().filter(|of| of.file == file).count()))
        };
        count().unwrap_or(0)
    }

    /// The name of a file from the root of the repository, tracked.
    fn name_of(&self, file: &Path) -> Option<String> {
        let work = self.commented.work;
        work.with(|work| super::name_in(&work.as_ref()?.as_ref()?.root, file))
    }

    pub fn go_to_comment(&self, comment: &ListedComment) {
        let root = self
            .commented
            .work
            .with_untracked(|work| Some(work.as_ref()?.as_ref()?.root.clone()));
        let (Some(root), Some((is_old, line))) = (root, comment.goes_to()) else {
            return;
        };
        let path = root.join(&comment.file);
        let listed = self.review.with_untracked(|review| {
            let files = &review.as_ref()?.as_ref().ok()?.files;
            Some(files[super::find(files, &path).ok()?].clone())
        });
        let focus = self.main_split.common.focus;
        if let Some(file) = listed {
            if let Some(diff) = self.open(&file) {
                focus.set(Focus::Workbench);
                let side = if is_old { Side::Left } else { Side::Right };
                diff.go_to_line(side, line);
            }
            return;
        }
        if comment.is_file_gone {
            let message = format!("{} is gone.", comment.file);
            self.main_split.common.show_error("Go to Comment", message);
        } else {
            let location = EditorLocation {
                path,
                position: Some(EditorPosition::Line(line)),
                scroll_offset: None,
                ignore_unconfirmed: false,
                same_editor_tab: false,
            };
            self.main_split.go_to_location(location, None);
        }
    }

    /// Brings the one back that was deleted last, in whatever file.
    pub fn bring_back_last(&self) {
        let Some(comments) = self.commented.comments.get_untracked() else {
            return;
        };
        let last = comments.all().with_untracked(|all| {
            let deleted = all.iter().flatten();
            let deleted = deleted.filter(|of| of.is_deleted && !of.is_over);
            let last = deleted.max_by_key(|of| of.changed);
            last.map(|of| of.id.clone())
        });
        if let Some(id) = last {
            comments.change(&id, |comment| comment.bring_back());
        }
    }

    /// The file of the active editor from the root of the repository, whether its caret is in the old
    /// text, and the line there.
    fn place_of_caret(&self) -> Option<(String, bool, usize)> {
        Effect::untrack(|| {
            let file = self.name_of(&self.main_split.active_path()?)?;
            let (side, line) = match self.main_split.active_diff() {
                Some(diff) => diff.line_of_caret(),
                None => {
                    let editor = self.main_split.active_editor.get()?;
                    let offset = editor.cursor().with(|cursor| cursor.offset());
                    (Side::Right, editor.editor.line_of_offset(offset))
                }
            };
            Some((file, side == Side::Left, line))
        })
    }
}
