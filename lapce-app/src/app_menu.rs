//! The menu bar of macOS while Lapce has no window.

use floem::{
    Application, Menu, Submenu,
    file::FileDialog,
    reactive::{Effect, Scope, SignalGet},
};

use crate::{
    app::{AppCommand, AppData, hide_entries},
    keypress::KeyPressData,
};

impl AppData {
    /// Gives the menu bar what Lapce does without a window, with the keys of the keymap.
    pub(crate) fn keep_app_menu(&self) {
        let app = self.clone();
        Effect::new(move |_| {
            let config = app.config.get();
            let scope = Scope::new();
            let keys = KeyPressData::new(scope, &config);
            Application::set_menu(app.menu_without_a_window(&keys));
            scope.dispose();
        });
    }

    fn menu_without_a_window(&self, keys: &KeyPressData) -> Menu {
        let command = self.app_command;
        let new_window =
            move || command.send(AppCommand::NewWindow { folder: None });
        let open_folder = move || {
            let dialog = FileDialog::new().title("Choose a folder");
            dialog.select_directories().open(move |chosen| {
                let folder =
                    chosen.and_then(|chosen| chosen.paths().last().cloned());
                if folder.is_some() {
                    command.send(AppCommand::NewWindow { folder });
                }
            });
        };
        let quit = move || command.send(AppCommand::Quit);
        let entry = |menu: Submenu, name: &str, id: &str, does: Box<dyn Fn()>| {
            menu.item(name, |i| {
                let item = i.action(does);
                match keys.menu_key(id) {
                    Some(key) => item.accelerator(key),
                    None => item,
                }
            })
        };
        Menu::new()
            .submenu("Lapce", |menu| {
                let menu = hide_entries(menu, Some(keys)).separator();
                entry(menu, "Quit Lapce", "quit", Box::new(quit))
            })
            .submenu("File", |menu| {
                let menu =
                    entry(menu, "New Window", "new_window", Box::new(new_window));
                entry(menu, "Open Folder", "open_folder", Box::new(open_folder))
            })
    }
}
