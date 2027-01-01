use std::{
    borrow::Cow,
    fs,
    fs::File,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Result, anyhow};
use floem_editor_core::buffer::rope_text::CharIndicesJoin;
use floem_rope::{RopeDelta, interval::IntervalBounds, rope::Rope};
use lapce_core::encoding::offset_utf8_to_utf16;
use lapce_rpc::{
    buffer::BufferId,
    disk::{DiskStamp, Overwrite},
};
use lsp_types::*;

use crate::disk;

/// How a save ended that got as far as the disk.
#[derive(Debug, PartialEq)]
pub enum Saved {
    Written,
    /// Nothing was written over this.
    Refused(DiskStamp),
    /// The write failed after it had begun.
    Broken(String),
}

#[derive(Clone)]
pub struct Buffer {
    pub language_id: &'static str,
    pub read_only: bool,
    pub id: BufferId,
    pub rope: Rope,
    pub path: PathBuf,
    pub rev: u64,
    /// When the file was last written, as of the last time it was read or saved here. `None` if
    /// there was no file.
    pub mod_time: Option<SystemTime>,
    /// What was on disk when the text was read from it or last saved. A mere report of a change
    /// does not move it on.
    pub text_from: DiskStamp,
    /// Whether another program has deleted the file. The text stays.
    pub deleted: bool,
    /// What was on disk before a save that broke off, and what that save has left there.
    kept: Option<(disk::KeptCopy, DiskStamp)>,
}

impl Buffer {
    pub fn new(id: BufferId, path: PathBuf) -> Buffer {
        let read = disk::read(&path);
        let (text_from, mod_time) = match &read {
            Ok(read) => (read.stamp.clone(), read.mod_time),
            Err(_) => (DiskStamp::NoFile, None),
        };
        let (s, read_only) = match read.map(|read| String::from_utf8(read.bytes)) {
            Ok(Ok(s)) => (s, false),
            Ok(Err(err)) => (format!("Not supported: {}", err.utf8_error()), true),
            Err(err) => match err.kind() {
                ErrorKind::PermissionDenied => {
                    ("Permission Denied".to_string(), true)
                }
                ErrorKind::NotFound => ("".to_string(), false),
                ErrorKind::OutOfMemory => {
                    ("File too big (out of memory)".to_string(), false)
                }
                _ => (format!("Not supported: {err}"), true),
            },
        };
        let rope = Rope::from(s);
        let rev = u64::from(!rope.is_empty());
        let language_id = language_id_from_path(&path).unwrap_or("");
        Buffer {
            id,
            rope,
            read_only,
            path,
            language_id,
            rev,
            mod_time,
            text_from,
            deleted: false,
            kept: None,
        }
    }

    /// Goes on as the file at `path`, whose name can be that of another language.
    pub fn set_path(&mut self, path: PathBuf) {
        self.language_id = language_id_from_path(&path).unwrap_or("");
        if let Some((copy, _)) = &mut self.kept {
            copy.goes_beside(&path);
        }
        self.path = path;
    }

    fn can_write_over(&self, on_disk: &DiskStamp, over: &Overwrite) -> bool {
        *on_disk == DiskStamp::NoFile
            || *on_disk == self.text_from
            || match over {
                Overwrite::Anything => true,
                Overwrite::Nothing => false,
                Overwrite::Only(known) => on_disk == known,
            }
    }

    fn chunks(&self) -> impl Iterator<Item = &[u8]> {
        self.rope.iter_chunks(..).map(str::as_bytes)
    }

    fn is_text_of(&self, on_disk: &DiskStamp) -> bool {
        matches!(on_disk, DiskStamp::Bytes(_))
            && *on_disk == disk::stamp_from_bytes(self.chunks())
    }

    /// The disk has the text already.
    fn is_on_disk_as(&mut self, on_disk: DiskStamp) {
        self.mod_time = get_mod_time(&self.path);
        self.text_from = on_disk;
        self.deleted = false;
    }

    /// What is on disk, if a save would be refused for it.
    pub fn check_save(&mut self, over: &Overwrite) -> io::Result<Option<DiskStamp>> {
        let on_disk = disk::stamp(&self.path)?;
        if self.can_write_over(&on_disk, over) {
            return Ok(None);
        }
        if !self.is_text_of(&on_disk) {
            return Ok(Some(on_disk));
        }
        self.is_on_disk_as(on_disk);
        Ok(None)
    }

    /// Writes the text to the file, unless something else is there than what the text comes from
    /// and `over` allows.
    pub fn save(
        &mut self,
        rev: u64,
        create_parents: bool,
        over: &Overwrite,
    ) -> Result<Saved> {
        if self.read_only {
            return Err(anyhow!("can't save to read only file"));
        }

        if self.rev != rev {
            return Err(anyhow!("not the right rev"));
        }
        let path = if self.path.is_symlink() {
            self.path.canonicalize()?
        } else {
            self.path.clone()
        };
        if create_parents {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
        }

        let remove = |copy: Option<disk::KeptCopy>| {
            if let Some(copy) = copy {
                copy.remove();
            }
        };
        let mut copy = None;
        let mut copy_of = None;
        // The copy takes time, so the file is looked at once more after it. Nothing comes between the
        // last look and the write.
        loop {
            let on_disk = match disk::stamp(&path) {
                Ok(on_disk) => on_disk,
                Err(err) => {
                    remove(copy);
                    return Err(err.into());
                }
            };
            if !self.can_write_over(&on_disk, over) {
                remove(copy);
                if !self.is_text_of(&on_disk) {
                    return Ok(Saved::Refused(on_disk));
                }
                self.is_on_disk_as(on_disk);
                return Ok(Saved::Written);
            }
            // What a save that broke off has left needs no copy: it is half of a text that is here
            // whole.
            self.kept.take_if(|(_, left)| *left != on_disk);
            let is_copied = copy_of.as_ref() == Some(&on_disk)
                || (copy.is_some() && *over == Overwrite::Anything);
            if is_copied || self.kept.is_some() || on_disk == DiskStamp::NoFile {
                break;
            }
            remove(copy.take());
            copy = Some(disk::KeptCopy::make(&path)?);
            copy_of = Some(on_disk);
            #[cfg(test)]
            if let Some(act) = tests::AFTER_COPY.take() {
                act();
            }
        }

        let opened = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path);
        let mut f = match opened {
            Ok(f) => f,
            Err(err) => {
                remove(copy);
                return Err(err.into());
            }
        };
        if let Err(err) = write_all(&mut f, self.chunks()) {
            drop(f);
            self.mod_time = get_mod_time(&path);
            let mut message = err.to_string();
            let copy = copy.or(self.kept.take().map(|(copy, _)| copy));
            if let Some(copy) = &copy {
                let copy = copy.path.display();
                message += &format!(". What was on disk before is kept in {copy}");
            }
            if let Ok(left) = disk::stamp(&path) {
                self.kept = copy.map(|copy| (copy, left.clone()));
                self.text_from = left;
            }
            return Ok(Saved::Broken(message));
        }

        // Windows can write the time as the file closes. Elsewhere that of the open file is surely
        // of this write.
        let metadata = if cfg!(windows) {
            drop(f);
            fs::metadata(&path)
        } else {
            f.metadata()
        };
        self.mod_time = metadata.as_ref().ok().and_then(|m| m.modified().ok());
        self.text_from = metadata
            .ok()
            .and_then(|metadata| disk::stamp_from_metadata(&metadata))
            .unwrap_or_else(|| disk::stamp_from_bytes(self.chunks()));
        self.deleted = false;
        remove(copy.or(self.kept.take().map(|(copy, _)| copy)));

        Ok(Saved::Written)
    }

    pub fn update(
        &mut self,
        delta: &RopeDelta,
        rev: u64,
    ) -> Option<TextDocumentContentChangeEvent> {
        if self.rev + 1 != rev {
            return None;
        }
        self.rev += 1;
        let content_change = get_document_content_changes(delta, self);
        self.rope = delta.apply(&self.rope);
        Some(
            content_change.unwrap_or_else(|| TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: self.get_document(),
            }),
        )
    }

    pub fn get_document(&self) -> String {
        self.rope.to_string()
    }

    pub fn offset_of_line(&self, line: usize) -> usize {
        self.rope.offset_of_line(line)
    }

    pub fn line_of_offset(&self, offset: usize) -> usize {
        self.rope.line_of_offset(offset)
    }

    pub fn offset_to_line_col(&self, offset: usize) -> (usize, usize) {
        let line = self.line_of_offset(offset);
        (line, offset - self.offset_of_line(line))
    }

    /// Converts a UTF8 offset to a UTF16 LSP position  
    pub fn offset_to_position(&self, offset: usize) -> Position {
        let (line, col) = self.offset_to_line_col(offset);
        // Get the offset of line to make the conversion cheaper, rather than working
        // from the very start of the document to `offset`
        let line_offset = self.offset_of_line(line);
        let utf16_col =
            offset_utf8_to_utf16(self.char_indices_iter(line_offset..), col);

        Position {
            line: line as u32,
            character: utf16_col as u32,
        }
    }

    pub fn slice_to_cow<T: IntervalBounds>(&self, range: T) -> Cow<'_, str> {
        self.rope.slice_to_cow(range)
    }

    pub fn line_to_cow(&self, line: usize) -> Cow<'_, str> {
        self.rope
            .slice_to_cow(self.offset_of_line(line)..self.offset_of_line(line + 1))
    }

    /// Iterate over (utf8_offset, char) values in the given range  
    /// This uses `iter_chunks` and so does not allocate, compared to `slice_to_cow` which can
    pub fn char_indices_iter<T: IntervalBounds>(
        &self,
        range: T,
    ) -> impl Iterator<Item = (usize, char)> + '_ {
        CharIndicesJoin::new(self.rope.iter_chunks(range).map(str::char_indices))
    }

    pub fn len(&self) -> usize {
        self.rope.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub fn language_id_from_path(path: &Path) -> Option<&'static str> {
    // recommended language_id values
    // https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocumentItem
    Some(match path.extension() {
        Some(ext) => {
            match ext.to_str()? {
                "C" | "H" => "cpp",
                "M" => "objective-c",
                // stop case-sensitive matching
                ext => match ext.to_lowercase().as_str() {
                    "bat" => "bat",
                    // spellchecker:ignore-next-line
                    "clj" | "cljs" | "cljc" | "edn" => "clojure",
                    "coffee" => "coffeescript",
                    "c" | "h" => "c",
                    "cpp" | "hpp" | "cxx" | "hxx" | "c++" | "h++" | "cc" | "hh" => {
                        "cpp"
                    }
                    "cs" | "csx" => "csharp",
                    "css" => "css",
                    "d" | "di" | "dlang" => "dlang",
                    "diff" | "patch" => "diff",
                    "dart" => "dart",
                    "dockerfile" => "dockerfile",
                    "elm" => "elm",
                    "ex" | "exs" => "elixir",
                    "erl" | "hrl" => "erlang",
                    "fs" | "fsi" | "fsx" | "fsscript" => "fsharp",
                    "git-commit" | "git-rebase" => "git",
                    "go" => "go",
                    "groovy" | "gvy" | "gy" | "gsh" => "groovy",
                    "hbs" => "handlebars",
                    "htm" | "html" | "xhtml" => "html",
                    "ini" => "ini",
                    "java" | "class" => "java",
                    "jinja" | "j2" => "jinja2",
                    "js" => "javascript",
                    "jsx" => "javascriptreact",
                    "json" => "json",
                    "jl" => "julia",
                    "kt" => "kotlin",
                    "kts" => "kotlinbuildscript",
                    "less" => "less",
                    "lua" => "lua",
                    "makefile" | "gnumakefile" => "makefile",
                    "md" | "markdown" => "markdown",
                    "m" => "objective-c",
                    "mm" => "objective-cpp",
                    "plx" | "pl" | "pm" | "xs" | "t" | "pod" | "cgi" => "perl",
                    "p6" | "pm6" | "pod6" | "t6" | "raku" | "rakumod"
                    | "rakudoc" | "rakutest" => "perl6",
                    "php" | "phtml" | "pht" | "phps" => "php",
                    "proto" => "proto",
                    "ps1" | "ps1xml" | "psc1" | "psm1" | "psd1" | "pssc"
                    | "psrc" => "powershell",
                    "py" | "pyi" | "pyc" | "pyd" | "pyw" => "python",
                    "r" => "r",
                    "rb" => "ruby",
                    "rs" => "rust",
                    "scss" | "sass" => "scss",
                    "sc" | "scala" => "scala",
                    "sh" | "bash" | "zsh" => "shellscript",
                    "sql" => "sql",
                    "swift" => "swift",
                    "svelte" => "svelte",
                    "thrift" => "thrift",
                    "toml" => "toml",
                    "ts" => "typescript",
                    "tsx" => "typescriptreact",
                    "tex" => "tex",
                    "vb" => "vb",
                    "xml" | "csproj" => "xml",
                    "xsl" => "xsl",
                    "yml" | "yaml" => "yaml",
                    "zig" => "zig",
                    "vue" => "vue",
                    _ => return None,
                },
            }
        }
        // Handle paths without extension
        #[allow(clippy::match_single_binding)]
        None => match path.file_name()?.to_str()? {
            // case-insensitive matching
            filename => match filename.to_lowercase().as_str() {
                "dockerfile" => "dockerfile",
                "makefile" | "gnumakefile" => "makefile",
                _ => return None,
            },
        },
    })
}

fn get_document_content_changes(
    delta: &RopeDelta,
    buffer: &Buffer,
) -> Option<TextDocumentContentChangeEvent> {
    let (interval, _) = delta.summary();
    let (start, end) = interval.start_end();

    // TODO: Handle more trivial cases like typing when there's a selection or transpose
    if let Some(node) = delta.as_simple_insert() {
        let (start, end) = interval.start_end();
        let start = buffer.offset_to_position(start);

        let end = buffer.offset_to_position(end);

        Some(TextDocumentContentChangeEvent {
            range: Some(Range { start, end }),
            range_length: None,
            text: String::from(node),
        })
    }
    // Or a simple delete
    else if delta.is_simple_delete() {
        let end_position = buffer.offset_to_position(end);

        let start = buffer.offset_to_position(start);

        Some(TextDocumentContentChangeEvent {
            range: Some(Range {
                start,
                end: end_position,
            }),
            range_length: None,
            text: String::new(),
        })
    } else {
        None
    }
}

fn write_all<'a>(
    file: &mut File,
    parts: impl Iterator<Item = &'a [u8]>,
) -> io::Result<()> {
    #[cfg(test)]
    let mut left = tests::WRITES_LEFT.take();
    for part in parts {
        #[cfg(test)]
        if let Some(left) = &mut left {
            file.write_all(&part[..part.len().min(*left)])?;
            *left = left.saturating_sub(part.len());
            if *left == 0 {
                return Err(io::Error::other("the disk is full"));
            }
            continue;
        }
        file.write_all(part)?;
    }
    file.flush()
}

/// Returns the modification timestamp for the file at a given path,
/// if present.
pub fn get_mod_time<P: AsRef<Path>>(path: P) -> Option<SystemTime> {
    File::open(path)
        .and_then(|f| f.metadata())
        .and_then(|meta| meta.modified())
        .ok()
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, path::Path};

    use floem_rope::Rope;
    use lapce_rpc::{
        buffer::BufferId,
        disk::{DiskStamp, Overwrite},
    };

    use super::{Buffer, Saved};
    use crate::disk;

    thread_local! {
        /// Runs once, right after the next save has made its copy.
        pub static AFTER_COPY: Cell<Option<Box<dyn FnOnce()>>> =
            const { Cell::new(None) };
        /// How many bytes the next save can write before the disk is full.
        pub static WRITES_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    fn open(path: &Path, text: &str) -> Buffer {
        let mut buffer = Buffer::new(BufferId::next(), path.to_path_buf());
        buffer.rope = Rope::from(text);
        buffer
    }

    fn save(buffer: &mut Buffer, over: &Overwrite) -> Saved {
        buffer.save(buffer.rev, true, over).unwrap()
    }

    /// Saves "mine, longer" over "alpha", and the disk is full after four bytes.
    fn a_broken_save(path: &Path) -> Buffer {
        std::fs::write(path, "alpha").unwrap();
        let mut buffer = open(path, "mine, longer");
        WRITES_LEFT.set(Some(4));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(matches!(ended, Saved::Broken(_)), "{ended:?}");
        assert_eq!(std::fs::read_to_string(path).unwrap(), "mine");
        buffer
    }

    #[test]
    fn a_save_after_one_that_broke_off_is_not_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine, longer");
    }

    #[test]
    fn a_change_after_a_save_that_broke_off_is_not_written_over() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        std::fs::write(&path, "theirs").unwrap();
        let theirs = disk::stamp(&path).unwrap();
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert_eq!(ended, Saved::Refused(theirs));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
    }

    #[test]
    fn a_save_writes_over_what_it_names_and_no_other_change() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        std::fs::write(&path, "one").unwrap();
        let one = disk::stamp(&path).unwrap();
        std::fs::write(&path, "two").unwrap();
        let two = disk::stamp(&path).unwrap();
        let ended = save(&mut buffer, &Overwrite::Only(one));
        assert_eq!(ended, Saved::Refused(two.clone()));
        // The copy that a save keeps while it writes does not stay either.
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        assert_eq!(save(&mut buffer, &Overwrite::Only(two)), Saved::Written);
        assert_eq!(buffer.text_from, disk::stamp(&path).unwrap());
        std::fs::write(&path, "three").unwrap();
        assert_eq!(save(&mut buffer, &Overwrite::Anything), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn a_check_refuses_what_the_save_would() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let mut check = |over: &Overwrite| buffer.check_save(over).unwrap();
        assert_eq!(check(&Overwrite::Nothing), None);
        std::fs::write(&path, "theirs").unwrap();
        let theirs = disk::stamp(&path).unwrap();
        assert_eq!(check(&Overwrite::Nothing), Some(theirs.clone()));
        assert_eq!(check(&Overwrite::Only(theirs)), None);
        std::fs::write(&path, "mine").unwrap();
        assert_eq!(check(&Overwrite::Nothing), None);
        // The disk had the text, so what a formatter makes of it can be written.
        buffer.rope = Rope::from("mine, formatted");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(buffer.check_save(&Overwrite::Nothing).unwrap(), None);
    }

    #[test]
    fn a_large_file_is_asked_about_only_once_it_has_changed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(17 * 1024 * 1024).unwrap();
        let mut buffer = Buffer::new(BufferId::next(), path.clone());
        assert!(matches!(buffer.text_from, DiskStamp::Large { .. }));
        for _ in 0..2 {
            assert_eq!(buffer.check_save(&Overwrite::Nothing).unwrap(), None);
            assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
            assert!(matches!(buffer.text_from, DiskStamp::Large { .. }));
        }
        file.set_len(18 * 1024 * 1024).unwrap();
        let theirs = disk::stamp(&path).unwrap();
        let checked = buffer.check_save(&Overwrite::Nothing).unwrap();
        assert_eq!(checked, Some(theirs.clone()));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert_eq!(ended, Saved::Refused(theirs.clone()));
        let ended = save(&mut buffer, &Overwrite::Only(theirs));
        assert_eq!(ended, Saved::Written);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 17 * 1024 * 1024);
    }

    /// The names in `folder`, sorted, but for a.txt.
    fn beside(folder: &Path) -> Vec<String> {
        let names = std::fs::read_dir(folder).unwrap();
        let name =
            |entry: std::fs::DirEntry| entry.file_name().into_string().unwrap();
        let mut names: Vec<_> = names.map(|entry| name(entry.unwrap())).collect();
        names.retain(|name| name != "a.txt");
        names.sort();
        names
    }

    /// Whether the file cannot be written then: root can all the same.
    fn set_readonly(path: &Path, readonly: bool) -> bool {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(readonly);
        std::fs::set_permissions(path, permissions).unwrap();
        std::fs::File::options().write(true).open(path).is_err()
    }

    #[test]
    fn a_bak_file_of_the_persons_own_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let bak = folder.path().join("a.txt.bak");
        std::fs::write(&path, "alpha").unwrap();
        std::fs::write(&bak, "my own").unwrap();
        let stays = |after: &str| {
            let text = std::fs::read_to_string(&bak);
            assert_eq!(text.ok().as_deref(), Some("my own"), "after {after}");
        };
        let mut buffer = open(&path, "mine, longer");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        stays("a save");
        WRITES_LEFT.set(Some(4));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(matches!(ended, Saved::Broken(_)), "{ended:?}");
        stays("a save that broke off");
        std::fs::write(&path, "theirs").unwrap();
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(matches!(ended, Saved::Refused(_)), "{ended:?}");
        stays("a refused save");
    }

    #[test]
    fn a_file_that_cannot_be_written_has_no_copy_left_beside_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let is_readonly = set_readonly(&path, true);
        let ended = buffer.save(buffer.rev, true, &Overwrite::Nothing);
        assert_eq!(ended.is_err(), is_readonly);
        assert!(beside(folder.path()).is_empty());
        set_readonly(&path, false);
    }

    #[test]
    fn a_save_that_breaks_off_keeps_what_was_there_until_one_works() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine, longer");
        // The second one finds the half that the first one left, which needs no copy.
        for left in [4, 6] {
            WRITES_LEFT.set(Some(left));
            let ended = save(&mut buffer, &Overwrite::Nothing);
            let Saved::Broken(message) = ended else {
                panic!("{ended:?}");
            };
            let names = beside(folder.path());
            let [copy] = names.as_slice() else {
                panic!("{names:?}");
            };
            assert!(message.contains(copy), "{message:?} names {copy:?}");
            let kept = std::fs::read_to_string(folder.path().join(copy));
            assert_eq!(kept.unwrap(), "alpha");
        }
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine, longer");
        assert!(beside(folder.path()).is_empty());
    }

    /// The file has only half of Lapce's text then.
    #[test]
    fn a_kept_copy_outlives_a_save_that_cannot_begin() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        if set_readonly(&path, true) {
            let ended = buffer.save(buffer.rev, true, &Overwrite::Nothing);
            assert!(ended.is_err(), "{ended:?}");
            assert_eq!(beside(folder.path()).len(), 1);
        }
        set_readonly(&path, false);
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert!(beside(folder.path()).is_empty());
    }

    #[test]
    fn a_kept_copy_that_was_changed_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        let names = beside(folder.path());
        let copy = folder.path().join(&names[0]);
        std::fs::write(&copy, "alpha, and more").unwrap();
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "alpha, and more");
    }

    #[test]
    fn a_file_of_the_longest_name_can_be_saved() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("n".repeat(255));
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_copy_is_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        a_broken_save(&folder.path().join("a.txt"));
        let copy = folder.path().join(&beside(folder.path())[0]);
        let mode = std::fs::metadata(copy).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    #[test]
    fn a_text_can_come_from_no_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = open(&path, "mine");
        assert_eq!(buffer.text_from, DiskStamp::NoFile);
        std::fs::write(&path, "").unwrap();
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert!(
            matches!(ended, Saved::Refused(_)),
            "an empty file is one too"
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
    }

    #[test]
    fn a_change_during_the_copy_is_not_written_over() {
        for over in [
            Overwrite::Nothing,
            Overwrite::Only(disk::stamp_from_bytes([b"alpha".as_slice()])),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("a.txt");
            std::fs::write(&path, "alpha").unwrap();
            let mut buffer = open(&path, "mine");
            let theirs = path.clone();
            AFTER_COPY.set(Some(Box::new(move || {
                std::fs::write(theirs, "theirs").unwrap()
            })));
            assert_eq!(
                save(&mut buffer, &over),
                Saved::Refused(disk::stamp(&path).unwrap())
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
            assert!(
                beside(folder.path()).is_empty(),
                "{:?}",
                beside(folder.path())
            );
        }
    }

    #[test]
    fn a_file_deleted_during_the_copy_is_written_again() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let gone = path.clone();
        AFTER_COPY.set(Some(Box::new(move || std::fs::remove_file(gone).unwrap())));
        let ended = save(&mut buffer, &Overwrite::Nothing);
        assert_eq!(ended, Saved::Written);
        assert!(
            beside(folder.path()).is_empty(),
            "{:?}",
            beside(folder.path())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_after_the_copy_has_none_left_beside_it() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let mut buffer = open(&path, "mine");
        let shut = path.clone();
        AFTER_COPY.set(Some(Box::new(move || {
            std::fs::set_permissions(shut, std::fs::Permissions::from_mode(0o000))
                .unwrap()
        })));
        let ended = buffer.save(buffer.rev, true, &Overwrite::Nothing);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .unwrap();
        // Root can read it all the same.
        assert!(
            beside(folder.path()).is_empty(),
            "{ended:?} leaves {:?}",
            beside(folder.path())
        );
    }

    #[test]
    fn a_file_with_the_name_of_the_copy_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        for name in ["a.txt.lapce-copy", "a.txt.lapce-copy2"] {
            std::fs::write(folder.path().join(name), "my own").unwrap();
        }
        let mut buffer = open(&path, "mine, longer");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        WRITES_LEFT.set(Some(4));
        let Saved::Broken(message) = save(&mut buffer, &Overwrite::Nothing) else {
            panic!()
        };
        assert!(message.contains("a.txt.lapce-copy3"), "{message}");
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(
            beside(folder.path()),
            ["a.txt.lapce-copy", "a.txt.lapce-copy2"]
        );
        for name in beside(folder.path()) {
            assert_eq!(
                std::fs::read_to_string(folder.path().join(name)).unwrap(),
                "my own"
            );
        }
    }

    /// What another program wrote over our half gets a copy of its own before it is written over.
    #[test]
    fn a_change_over_the_half_gets_a_copy_too() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let mut buffer = a_broken_save(&path);
        std::fs::write(&path, "theirs").unwrap();
        let theirs = disk::stamp(&path).unwrap();
        WRITES_LEFT.set(Some(4));
        let Saved::Broken(message) = save(&mut buffer, &Overwrite::Only(theirs))
        else {
            panic!()
        };
        assert!(message.contains("a.txt.lapce-copy2"), "{message}");
        let read =
            |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!(
            (
                read("a.txt.lapce-copy").as_str(),
                read("a.txt.lapce-copy2").as_str()
            ),
            ("alpha", "theirs")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_has_its_copy_beside_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let (real, links) =
            (folder.path().join("real"), folder.path().join("links"));
        std::fs::create_dir(&real).unwrap();
        std::fs::create_dir(&links).unwrap();
        std::fs::write(real.join("b.txt"), "alpha").unwrap();
        std::os::unix::fs::symlink(real.join("b.txt"), links.join("a.txt")).unwrap();
        let mut buffer = open(&links.join("a.txt"), "mine, longer");
        WRITES_LEFT.set(Some(4));
        assert!(matches!(
            save(&mut buffer, &Overwrite::Nothing),
            Saved::Broken(_)
        ));
        assert_eq!(
            std::fs::read_to_string(real.join("b.txt.lapce-copy")).unwrap(),
            "alpha"
        );
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert!(links.join("a.txt").is_symlink());
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&links).unwrap().count(), 1);
    }

    #[test]
    fn a_kept_copy_goes_after_its_folder_is_renamed() {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("old"), folder.path().join("new"));
        std::fs::create_dir(&old).unwrap();
        let mut buffer = a_broken_save(&old.join("a.txt"));
        std::fs::rename(&old, &new).unwrap();
        buffer.set_path(new.join("a.txt"));
        assert_eq!(beside(&new).len(), 1);
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert!(beside(&new).is_empty());
        // The file alone gets another name, and its copy keeps its own.
        WRITES_LEFT.set(Some(4));
        assert!(matches!(
            save(&mut buffer, &Overwrite::Nothing),
            Saved::Broken(_)
        ));
        std::fs::rename(new.join("a.txt"), new.join("z.txt")).unwrap();
        buffer.set_path(new.join("z.txt"));
        assert_eq!(save(&mut buffer, &Overwrite::Nothing), Saved::Written);
        assert_eq!(beside(&new), ["z.txt"]);
    }
}
