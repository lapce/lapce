//! Quitting Lapce, also for a new version: one question for the unsaved text of all windows.

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use floem::{
    Application, Timer,
    file::FileDialog,
    reactive::{SignalGet, SignalUpdate, SignalWith},
    window::{Window, WindowId},
};
use itertools::Itertools;
use lsp_types::{MessageType, ShowMessageParams};

use crate::{
    alert::AlertButton, app::AppData, db::LapceDb, doc::DocContent,
    editor::EditorData, file_dialog::chosen, window::WindowData,
    window_tab::WindowTabData,
};

/// A document with unsaved text, in an editor that a tab has.
struct Unsaved {
    window: WindowData,
    /// Its window tab, and which one of the window's that is.
    tab: Rc<WindowTabData>,
    index: usize,
    editor: EditorData,
    name: String,
    /// The file, or `None` for an untitled one.
    path: Option<PathBuf>,
}

impl Unsaved {
    /// Whether the next start has the text. Of two window tabs with one folder the last to be
    /// stored has the session alone. Those without a folder share a list for each machine, with one
    /// text of a file.
    fn is_kept(&self, app: &AppData, all: &[Unsaved]) -> bool {
        let folder = |tab: &WindowTabData| {
            let workspace = &tab.workspace;
            workspace
                .path
                .clone()
                .map(|path| (workspace.kind.clone(), path))
        };
        let own = folder(&self.tab);
        if own.is_none() {
            let Some(path) = &self.path else {
                return true;
            };
            let machine = &self.tab.workspace.kind;
            let same = |other: &&Unsaved| {
                other.path.as_ref() == Some(path)
                    && other.tab.workspace.path.is_none()
                    && other.tab.workspace.kind == *machine
            };
            return all.iter().filter(same).count() == 1
                && !LapceDb::global().has_unsaved_text_of(machine, path);
        }
        let windows = app.windows.get_untracked();
        let same = windows
            .values()
            .flat_map(|window| window.window_tabs.get_untracked())
            .filter(|(_, tab)| folder(tab) == own)
            .count();
        same == 1
    }

    /// Shows its window tab, where what a save asks or tells is seen.
    fn come_to_front(&self, app: &AppData) {
        if self.window.active.get_untracked() != self.index {
            self.window.active.set(self.index);
        }
        app.bring_forward(self.window.window_id);
    }

    /// What the file can be called, from its name alone to its whole path.
    fn names(&self) -> Vec<String> {
        let mut names = vec![self.name.clone()];
        let Some(path) = &self.path else {
            return names;
        };
        if let Some(folder) = &self.tab.workspace.path
            && let Ok(in_folder) = path.strip_prefix(folder)
        {
            let name = Path::new(folder.file_name().unwrap_or_default());
            names.push(in_folder.display().to_string());
            names.push(name.join(in_folder).display().to_string());
        }
        names.push(path.display().to_string());
        names
    }
}

/// What is said as Lapce is about to leave.
pub struct Words {
    /// The title of what is said when a file gets no name.
    pub title: &'static str,
    /// The answer that leaves unsaved text as it is.
    pub without_saving: &'static str,
    /// What becomes of such text, where the next start has it and where it has not.
    pub kept: &'static str,
    pub lost: &'static str,
    /// Whether Enter saves. Not for a question that comes by itself, while one types.
    pub enter_saves: bool,
    /// What is said once the question is cancelled, where the key can have been meant for a text.
    pub cancelled: Option<&'static str>,
}

const QUIT: Words = Words {
    title: "Quit",
    without_saving: "Quit Without Saving",
    kept: "What you don't save is kept for the next start.",
    lost: "What you don't save will be lost.",
    enter_saves: true,
    cancelled: None,
};

/// Why Lapce leaves, and how, once no text is unsaved. Dropped before that if the person stays.
pub struct Leave {
    words: Words,
    go: RefCell<Option<Box<dyn FnOnce()>>>,
}

/// The [`Leave`] that was asked for last. The save of an earlier one leaves no more.
pub type Leaving = Rc<RefCell<Weak<Leave>>>;

impl Leave {
    pub fn new(words: Words, go: impl FnOnce() + 'static) -> Rc<Leave> {
        let go: Box<dyn FnOnce()> = Box::new(go);
        let go = RefCell::new(Some(go));
        Rc::new(Leave { words, go })
    }

    fn go(&self) {
        let go = self.go.take();
        if let Some(go) = go {
            go();
        }
    }
}

impl AppData {
    /// Quits, after a question in the front window if there is unsaved text in any.
    pub fn quit(&self) {
        let typing = self.typing.clone();
        self.leave(Leave::new(QUIT, move || {
            let composing = typing.composing();
            if composing.is_empty() {
                return Application::quit();
            }
            // What is composed in a field becomes part of its text as that loses the focus.
            for window in composing {
                Window::from(window).clear_focus();
            }
            Timer::after(Duration::ZERO, Application::quit);
        }));
    }

    /// Leaves as `leave` says, after a question in the front window if there is unsaved text in any.
    pub fn leave(&self, leave: Rc<Leave>) {
        let unsaved = self.unsaved();
        let front = self.active_window_tab();
        let (Some(front), false) = (front, unsaved.is_empty()) else {
            leave.go();
            return;
        };
        let last = self.leaving.borrow().upgrade();
        let is_same = last.is_some_and(|last| last.words.title == leave.words.title);
        let mut on_cancel = None;
        for window in self.windows.get_untracked().values() {
            for (_, tab) in window.window_tabs.get_untracked() {
                let alert = &tab.alert_data;
                let asks =
                    alert.active.get_untracked() && alert.is_leaving.get_untracked();
                if asks && is_same && tab.window_tab_id == front.window_tab_id {
                    self.bring_forward(window.window_id);
                    return;
                }
                if asks {
                    // What the last one was about ends with it, and is told as this one is cancelled.
                    on_cancel = on_cancel.or(alert.on_cancel.get_untracked());
                    alert.active.set(false);
                }
            }
        }

        *self.leaving.borrow_mut() = Rc::downgrade(&leave);

        let names = names(&unsaved);
        let (what, save) = match &names[..] {
            [name] => (name.clone(), "Save"),
            _ => (format!("{} files", names.len()), "Save All"),
        };
        let kept = unsaved.iter().all(|one| one.is_kept(self, &unsaved));
        let line = match kept {
            true => leave.words.kept,
            false => leave.words.lost,
        };
        let message = match names.len() {
            1 => line.to_string(),
            _ => format!("{}\n\n{line}", self.as_many_as_fit(&names, &front)),
        };

        let active = front.alert_data.active;
        let Words {
            title,
            enter_saves,
            cancelled,
            ..
        } = leave.words;
        let save_all = {
            let app = self.clone();
            let leave = leave.clone();
            move || {
                active.set(false);
                app.save_and_leave(&leave);
            }
        };
        let buttons = vec![
            AlertButton {
                text: save.to_string(),
                action: Rc::new(save_all),
            },
            AlertButton {
                text: leave.words.without_saving.to_string(),
                action: Rc::new(move || {
                    active.set(false);
                    leave.go();
                }),
            },
        ];
        front.show_alert(
            format!("Do you want to save the changes you made to {what}?"),
            message,
            buttons,
        );
        front.alert_data.enter_answers.set(enter_saves);
        front.alert_data.is_leaving.set(true);
        if let Some(cancelled) = cancelled {
            let tab = Rc::downgrade(&front);
            let say: Rc<dyn Fn()> = Rc::new(move || {
                let typ = MessageType::INFO;
                let message = cancelled.to_string();
                if let Some(tab) = tab.upgrade() {
                    tab.show_message(title, &ShowMessageParams { typ, message });
                }
            });
            on_cancel = Some(say);
        }
        front.alert_data.on_cancel.set(on_cancel);
        if let Some(window) = self.active_window() {
            self.bring_forward(window.window_id);
        }
    }

    /// Puts the window in front, out of the Dock or the taskbar too.
    pub(crate) fn bring_forward(&self, id: WindowId) {
        let window = Window::from(id);
        let is_minimized = window.is_minimized();
        if is_minimized {
            window.set_minimized(false);
        }
        if is_minimized || self.active_window.get_untracked() != id {
            window.focus();
        }
    }

    /// Each document with unsaved text once, by name.
    fn unsaved(&self) -> Vec<Unsaved> {
        let mut seen = HashSet::new();
        let mut all = Vec::new();
        for window in self.windows.get_untracked().values() {
            let tabs = window.window_tabs.get_untracked();
            for (index, (_, tab)) in tabs.into_iter().enumerate() {
                for editor in tab.main_split.editors.in_tabs() {
                    let doc = editor.doc();
                    if doc.is_pristine() || !seen.insert(doc.buffer_id) {
                        continue;
                    }
                    let (name, path) = match doc.content.get_untracked() {
                        DocContent::File { path, .. } => {
                            let name = path.file_name().unwrap_or_default();
                            (name.to_string_lossy().into_owned(), Some(path))
                        }
                        DocContent::Scratch { name, .. } => (name, None),
                        DocContent::Local
                        | DocContent::History(_)
                        | DocContent::Both { .. } => continue,
                    };
                    all.push(Unsaved {
                        window: window.clone(),
                        tab: tab.clone(),
                        index,
                        editor,
                        name,
                        path,
                    });
                }
            }
        }
        all.sort_by_cached_key(Unsaved::names);
        all
    }

    /// Saves one document after the other, and leaves when none is left. A save that fails or is
    /// given up ends it, and has said why.
    fn save_and_leave(&self, leave: &Rc<Leave>) {
        if !self.leaving.borrow().ptr_eq(&Rc::downgrade(leave)) {
            return;
        }
        let Some(next) = self.unsaved().into_iter().next() else {
            leave.go();
            return;
        };
        next.come_to_front(self);
        let app = self.clone();
        let leave = leave.clone();
        if next.path.is_some() {
            next.editor.save(true, move || app.save_and_leave(&leave));
            return;
        }
        FileDialog::new()
            .title(format!("Save {}", next.name))
            .save(move |file| {
                let path = chosen(file);
                app.save_untitled_and_leave(&next.editor, path, &leave);
            });
    }

    /// Goes on with the `path` that an untitled document was given, or none.
    pub fn save_untitled_and_leave(
        &self,
        editor: &EditorData,
        path: Option<PathBuf>,
        leave: &Rc<Leave>,
    ) {
        let doc = editor.doc();
        let Some(path) = path else {
            let name = doc.content.with_untracked(|content| match content {
                DocContent::Scratch { name, .. } => name.clone(),
                _ => String::new(),
            });
            let message = format!("Lapce stays open, {name} is not saved");
            editor.common.show_error(leave.words.title, message);
            leave.go.take();
            return;
        };
        let app = self.clone();
        let leave = leave.clone();
        let tab = self.unsaved().into_iter().find_map(|unsaved| {
            (unsaved.editor.doc().buffer_id == doc.buffer_id).then_some(unsaved.tab)
        });
        if let Some(tab) = tab {
            tab.main_split
                .save_as(doc, path, move || app.save_and_leave(&leave));
        }
    }

    /// The names on a line each, and how many more there are if the window is too low for all.
    fn as_many_as_fit(&self, names: &[String], tab: &WindowTabData) -> String {
        let font = tab.common.config.get_untracked().ui.font_size() as f64;
        let height = tab.layout_rect.get_untracked().height();
        // The icon, title, answers and margins of the question.
        let rest = 190.0 + 14.0 * font;
        let lines = ((height - rest) / (1.4 * font)).max(1.0) as usize;
        let per_line = (208.0 / (0.6 * font)).max(1.0) as usize;
        let mut used = 0;
        let fit = names
            .iter()
            .take_while(|name| {
                used += name.chars().count().div_ceil(per_line).max(1);
                used <= lines
            })
            .count();
        if fit == names.len() {
            return names.join("\n");
        }
        let shown = fit.saturating_sub(1).max(1);
        let more = names.len() - shown;
        format!("{}\nand {more} more", names[..shown].join("\n"))
    }
}

/// What to call each file, once: two windows can have one file each with a text of its own.
fn names(unsaved: &[Unsaved]) -> Vec<String> {
    let is_same = |one: &Unsaved, other: &Unsaved| {
        one.path.is_some()
            && one.path == other.path
            && one.tab.workspace.kind == other.tab.workspace.kind
    };
    let mut files: Vec<&Unsaved> = Vec::new();
    for unsaved in unsaved {
        if !files.iter().any(|file| is_same(file, unsaved)) {
            files.push(unsaved);
        }
    }
    // Those with one name are all called by the shortest that tells them apart.
    let by_name = files.iter().into_group_map_by(|file| &file.name);
    let call = |file: &Unsaved| {
        let same: Vec<_> = by_name[&file.name].iter().map(|f| f.names()).collect();
        let is_enough =
            |n: &usize| same.iter().map(|names| names.get(*n)).all_unique();
        let names = file.names();
        let n = (0..names.len()).find(is_enough).unwrap_or(names.len() - 1);
        names[n].clone()
    };
    files.iter().map(|file| call(file)).collect()
}
