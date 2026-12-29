//! The paths that the system's file dialogs give.

use std::{
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
};

use floem::file::FileInfo;

/// The path that was chosen in a file dialog, or none.
pub fn chosen(file: Option<FileInfo>) -> Option<PathBuf> {
    let file = file?;
    let path = file.paths().last();
    if path.is_none() {
        tracing::error!("No path");
    }
    path.map(|path| as_on_the_disk(path))
}

/// `path` with each name as the disk has it: macOS gives the accents of a name apart, and the same
/// file would open a second time. Links stay, as a folder may be open by one. A name that is not on
/// the disk yet has its accents put together, as they are typed.
pub fn as_on_the_disk(path: &Path) -> PathBuf {
    let mut on_disk = PathBuf::new();
    for part in path.components() {
        on_disk.push(part);
        let Component::Normal(name) = part else {
            continue;
        };
        match on_disk.symlink_metadata() {
            Ok(it) if it.is_symlink() => {}
            Ok(_) => {
                if let Ok(real) = on_disk.canonicalize()
                    && let Some(name) = real.file_name()
                {
                    on_disk.set_file_name(name);
                }
            }
            Err(_) => on_disk.set_file_name(put_together(name)),
        }
    }
    on_disk
}

#[cfg(target_os = "macos")]
fn put_together(name: &OsStr) -> OsString {
    use unicode_normalization::UnicodeNormalization;

    match name.to_str() {
        Some(name) => name.nfc().collect::<String>().into(),
        None => name.into(),
    }
}

#[cfg(not(target_os = "macos"))]
fn put_together(name: &OsStr) -> OsString {
    name.into()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::as_on_the_disk;

    /// Each is what macOS gives: accents apart.
    #[test]
    #[cfg(target_os = "macos")]
    fn a_name_is_as_on_the_disk_and_a_new_one_has_its_accents_put_together() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        for name in ["\u{e9}t\u{e9}", "cafe\u{301}"] {
            std::fs::create_dir(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("\u{fc}.txt"), "").unwrap();
        }
        for (given, expected) in [
            ("e\u{301}te\u{301}", "\u{e9}t\u{e9}"),
            ("e\u{301}te\u{301}/u\u{308}.txt", "\u{e9}t\u{e9}/\u{fc}.txt"),
            ("cafe\u{301}/u\u{308}.txt", "cafe\u{301}/\u{fc}.txt"),
            ("cafe\u{301}/ne\u{301}.txt", "cafe\u{301}/n\u{e9}.txt"),
            (
                "e\u{301}te\u{301}/ne\u{301}.txt",
                "\u{e9}t\u{e9}/n\u{e9}.txt",
            ),
        ] {
            let path = as_on_the_disk(&dir.join(given));
            let path = path.strip_prefix(&dir).unwrap();
            assert_eq!(path.as_os_str(), Path::new(expected).as_os_str());
        }
    }
}
