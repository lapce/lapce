//! What another program writes in the moment as a file is opened.

use std::{path::PathBuf, thread, time::Duration};

use floem::reactive::{SignalGet, SignalWith};
use lapce_app::command::InternalCommand;
use lapce_core::buffer::rope_text::RopeText;
use lapce_rpc::buffer::BufferId;

use crate::{
    driver::{Fixture, Lapce},
    tests::{open_confirmed, read_first_tab},
};

fn open(lapce: &Lapce, path: PathBuf) {
    read_first_tab(lapce, |tab| {
        let command = InternalCommand::OpenFile { path };
        tab.common.internal_command.send(command);
    });
}

/// The text of an open file, in view or not.
fn text_of(lapce: &Lapce, path: PathBuf) -> Option<String> {
    read_first_tab(lapce, move |tab| {
        let doc = tab.main_split.docs.get_untracked().get(&path).cloned()?;
        let text = || doc.buffer.with_untracked(|b| b.text().to_string());
        doc.loaded().then(text)
    })
}

/// Each is written right before others are opened, which begin to be watched then.
pub fn open_files_are_read_again_as_others_open() {
    let mut lapce = Lapce::start(Fixture::new().file("a.txt", "alpha\n"));
    let outside = tempfile::tempdir().unwrap();
    let inside = lapce.fixture.workspace().to_path_buf();
    open_confirmed(&mut lapce, "a.txt");
    let mut files = Vec::new();
    for n in 0..20 {
        for folder in [inside.as_path(), outside.path()] {
            let path = folder.join(format!("open{n}.txt"));
            std::fs::write(&path, "before\n").unwrap();
            open(&lapce, path.clone());
            lapce.wait_until_app("the file is open", |lapce| {
                text_of(lapce, path.clone()).as_deref() == Some("before\n")
            });
            files.push(path);
        }
    }
    let proxy = read_first_tab(&lapce, |tab| tab.common.proxy.clone());
    for (n, path) in files.iter().enumerate() {
        let others = ["a", "b", "c", "d"];
        let others =
            others.map(|other| outside.path().join(format!("{other}{n}.txt")));
        for other in &others {
            std::fs::write(other, "other\n").unwrap();
        }
        thread::sleep(Duration::from_millis(50));
        std::fs::write(path, "after\n").unwrap();
        for other in others {
            proxy.new_buffer(BufferId::next(), other, |_| {});
        }
        thread::sleep(Duration::from_millis(50));
    }
    let unread = |lapce: &Lapce| {
        let texts = files
            .iter()
            .map(|path| (path, text_of(lapce, path.clone())));
        let unread = texts.filter(|(_, text)| text.as_deref() != Some("after\n"));
        unread
            .map(|unread| format!("{unread:?}"))
            .collect::<Vec<_>>()
    };
    lapce.wait_until_app_or_tell(
        "all are read again",
        |lapce| unread(lapce).is_empty(),
        |lapce| unread(lapce).join("\n"),
    );
}
