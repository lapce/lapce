//! What is done with the comments of the work all together: they are gone through and copied.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use floem::reactive::Scope;
use floem::{
    Clipboard, Timer,
    reactive::{Effect, SignalGet, SignalUpdate, SignalWith},
};
use lapce_rpc::source_control::ReviewFile;

use super::{
    ReviewData,
    acts::OneAct,
    copied_text::text_to_copy,
    listed::{ListedComment, ListedComments},
    sent_text::text_to_send,
};
use crate::{
    caret_note::Why,
    db::LapceDb,
    editor::{
        EditorData,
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

/// Comments of the work, as the texts that are made of them.
pub(super) struct Chosen {
    /// Each by its id, with its text.
    pub ids: Vec<(String, String)>,
    pub to_copy: String,
    pub to_send: String,
}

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
        is_known: impl Fn(&ListedComments) -> bool + 'static,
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

    /// Gives `then` those that are new since they were last sent or copied, or all of them if none is
    /// or `takes_all`. If there is none, or they have no numbers, it says so.
    pub(super) fn with_chosen(
        &self,
        takes_all: bool,
        sends: bool,
        then: impl FnOnce(Chosen) + 'static,
    ) {
        self.commented.close();
        if let Some(comments) = self.commented.comments.get_untracked() {
            // Its number comes from there.
            comments.write();
        }
        let review = self.clone();
        self.once_listed(ListedComments::is_settled, move |listed, is_settled| {
            match review.chosen(listed, is_settled, takes_all, sends) {
                Ok(chosen) => then(chosen),
                Err(why) if sends => review.tell_here(why),
                Err(why) => review.tell(why),
            }
        });
    }

    fn chosen(
        &self,
        listed: &ListedComments,
        is_settled: bool,
        takes_all: bool,
        sends: bool,
    ) -> Result<Chosen, Why> {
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
            return Err(Why::NoComments);
        }
        // One without a number would be left out, and nobody would know.
        if !is_settled && to_copy.len() < wanted.len() {
            return Err(Why::NotSavedYet { sends });
        }
        Ok(Chosen {
            to_copy: text_to_copy(&heading, &to_copy),
            to_send: text_to_send(&heading, &to_copy),
            ids: wanted
                .into_iter()
                .map(|id| {
                    let text = self.comment_text(&id);
                    (id, text)
                })
                .collect(),
        })
    }

    /// Puts them on the clipboard.
    pub fn copy_comments(&self, takes_all: bool) {
        let review = self.clone();
        self.with_chosen(takes_all, false, move |chosen| {
            if review.copy(&chosen) {
                review.tell(Why::Copied(chosen.ids.len()));
            }
        });
    }

    pub(super) fn are_given(&self, chosen: &Chosen, is_sent: bool) {
        for (id, text) in &chosen.ids {
            // One that was changed meanwhile is new again.
            if self.comment_text(id) == *text {
                self.commented
                    .change(id, |comment| comment.set_given(is_sent));
            }
        }
    }

    fn comment_text(&self, id: &str) -> String {
        let comments = self.commented.comments.get_untracked();
        let text = comments.and_then(|of| of.one(id).text().try_get_untracked());
        text.unwrap_or_default()
    }

    fn copy(&self, chosen: &Chosen) -> bool {
        if !self.put_on_the_clipboard(chosen) {
            return false;
        }
        self.are_given(chosen, false);
        self.has_copied.update(|copied| *copied += 1);
        let has_copied = self.has_copied;
        Timer::after(SAYS_COPIED, move || {
            has_copied.try_update(|copied| *copied -= 1);
        });
        true
    }

    /// The comments stay as they are.
    pub(super) fn put_on_the_clipboard(&self, chosen: &Chosen) -> bool {
        if let Err(err) = Clipboard::set_contents(chosen.to_copy.clone()) {
            let message = format!("The comments could not be copied: {err:?}");
            self.main_split.common.show_error("Copy Comments", message);
            return false;
        }
        true
    }

    /// Says it under the caret of the editor that has the keys, if one has them.
    pub(super) fn tell(&self, why: Why) {
        if let Some(editor) = self.editor_with_keys() {
            editor.show_note(why);
        }
    }

    /// Says it there, or else in the panel.
    pub(super) fn tell_here(&self, why: Why) {
        match self.editor_with_keys() {
            Some(editor) => editor.show_note(why),
            None => self.note_in_panel.set(Some(why)),
        }
    }

    fn editor_with_keys(&self) -> Option<EditorData> {
        let has_keys =
            self.main_split.common.focus.get_untracked() == Focus::Workbench;
        self.main_split.key_editor().filter(|_| has_keys)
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
        if let Some(file) = Effect::untrack(|| self.name_of(file)) {
            self.go_to_next_comment_among(|of| of == file);
        }
    }

    /// Goes to the next comment in the files that `is_one` tells by their names, or to the first.
    pub(super) fn go_to_next_comment_among(&self, is_one: impl Fn(&str) -> bool) {
        let Some(listed) = self.listed.get_untracked() else {
            return;
        };
        let at = self.place_of_caret().filter(|(of, ..)| is_one(of));
        let of_file = |of: &&ListedComment| is_one(&of.file);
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
    pub(super) fn name_of(&self, file: &Path) -> Option<String> {
        let work = self.commented.work;
        work.with(|work| super::name_in(&work.as_ref()?.as_ref()?.root, file))
    }

    pub fn go_to_comment(&self, comment: &ListedComment) {
        let Some((is_old, line)) = comment.goes_to() else {
            return;
        };
        if comment.is_file_gone && !self.is_in_review(&comment.file) {
            let message = format!("{} is gone.", comment.file);
            self.main_split.common.show_error("Go to Comment", message);
        } else {
            self.go_to_line(&comment.file, is_old, line);
        }
    }

    /// Goes to a comment that `act` brought back, once it is known where it is.
    pub(super) fn go_to_brought_back(&self, id: String, act: OneAct) {
        let review = self.clone();
        let of = id.clone();
        self.once_listed(
            move |listed| listed.is_placed(&of),
            move |listed, is_known| {
                let is_there = |of: &ListedComment| is_known || of.in_list.is_some();
                let comment = listed.one(&id).filter(is_there);
                if let Some(comment) = comment.filter(|_| act.is_last()) {
                    review.go_to_comment(&comment);
                }
            },
        );
    }

    pub(super) fn path_of(&self, file: &str) -> Option<PathBuf> {
        let work = self.commented.work;
        work.with_untracked(|work| Some(work.as_ref()?.as_ref()?.root.join(file)))
    }

    fn is_in_review(&self, file: &str) -> bool {
        let path = self.path_of(file);
        path.is_some_and(|path| {
            self.review.with_untracked(|review| {
                let Some(Ok(review)) = review else {
                    return false;
                };
                super::find(&review.files, &path).is_ok()
            })
        })
    }

    pub(super) fn file_in_review(&self, path: &Path) -> Option<ReviewFile> {
        self.review.with_untracked(|review| {
            let files = &review.as_ref()?.as_ref().ok()?.files;
            Some(files[super::find(files, path).ok()?].clone())
        })
    }

    /// Opens a file by its name from the root of the repository, as its difference if it has one.
    pub(super) fn go_to_line(&self, file: &str, is_old: bool, line: usize) {
        let Some(path) = self.path_of(file) else {
            return;
        };
        let listed = self.file_in_review(&path);
        let focus = self.main_split.common.focus;
        if let Some(file) = listed {
            if let Some(diff) = self.open(&file) {
                focus.set(Focus::Workbench);
                let side = if is_old { Side::Left } else { Side::Right };
                diff.go_to_line(side, line);
            }
            return;
        }
        let location = EditorLocation {
            path,
            position: Some(EditorPosition::Line(line)),
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        self.main_split.go_to_location(location, None);
    }

    /// The file of the active editor from the root of the repository, whether its caret is in the old
    /// text, and the line there.
    pub(super) fn place_of_caret(&self) -> Option<(String, bool, usize)> {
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
