//! Reads files so that another program's write to one can be told.

use std::{
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use lapce_rpc::disk::DiskStamp;
use sha2::{Digest, Sha256};

/// Above this a file's time and length stand in for its bytes, so that a save does not read it.
const LARGE: u64 = 16 * 1024 * 1024;

pub struct OnDisk {
    pub bytes: Vec<u8>,
    pub stamp: DiskStamp,
    pub mod_time: Option<SystemTime>,
}

/// Reads the file at `path`. Its time and length are those from before the read, so a write in
/// between is not taken for known.
pub fn read(path: &Path) -> io::Result<OnDisk> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let stamp = match stamp_from_metadata(&metadata) {
        Some(stamp) => stamp,
        None => stamp_from_bytes([bytes.as_slice()]),
    };
    Ok(OnDisk {
        bytes,
        stamp,
        mod_time: metadata.modified().ok(),
    })
}

/// What is at `path` now.
pub fn stamp(path: &Path) -> io::Result<DiskStamp> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(DiskStamp::NoFile);
        }
        Err(err) => return Err(err),
    };
    if let Some(stamp) = stamp_from_metadata(&file.metadata()?) {
        return Ok(stamp);
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    Ok(DiskStamp::Bytes(format!("{:x}", hash.finalize())))
}

/// None for a file that is small enough to be known by its bytes.
pub fn stamp_from_metadata(metadata: &Metadata) -> Option<DiskStamp> {
    let since_1970 = |time: SystemTime| {
        let since = time.duration_since(UNIX_EPOCH).ok()?;
        Some((since.as_secs(), since.subsec_nanos()))
    };
    (metadata.len() > LARGE).then(|| DiskStamp::Large {
        len: metadata.len(),
        modified: metadata.modified().ok().and_then(since_1970),
    })
}

pub fn stamp_from_bytes<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> DiskStamp {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    DiskStamp::Bytes(format!("{:x}", hash.finalize()))
}

const COPY: &str = ".lapce-copy";

/// Whether the name is one that [`KeptCopy::make`] gives.
pub fn is_copy(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().contains(COPY))
}

/// What a file held before a save, in a file of Lapce's own beside it.
#[derive(Clone, Debug)]
pub struct KeptCopy {
    pub path: PathBuf,
    holds: DiskStamp,
}

impl KeptCopy {
    pub fn make(path: &Path) -> io::Result<KeptCopy> {
        let mut from = File::open(path)?;
        let (path, mut to) = create_beside(path)?;
        let copied = io::copy(&mut from, &mut to);
        drop(to);
        match copied.and_then(|_| stamp(&path)) {
            Ok(holds) => Ok(KeptCopy { path, holds }),
            Err(err) => {
                remove(&path);
                Err(err)
            }
        }
    }

    /// The file is at `path` now, and has taken the copy along if its folder was renamed.
    pub fn goes_beside(&mut self, path: &Path) {
        let moved = path.with_file_name(self.path.file_name().unwrap_or_default());
        if !self.path.exists() && moved.exists() {
            self.path = moved;
        }
    }

    /// Removes the copy, but not what another program has made of it.
    pub fn remove(self) {
        if stamp(&self.path).is_ok_and(|holds| holds == self.holds) {
            remove(&self.path);
        }
    }
}

fn remove(path: &Path) {
    if let Err(err) = fs::remove_file(path) {
        tracing::error!("{path:?} stays: {err:?}");
    }
}

/// Makes a file under a name that none has. Only its owner can read it, as the one it is a copy of
/// can be secret.
fn create_beside(path: &Path) -> io::Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut start = path.file_name().unwrap_or_default().to_os_string();
    let mut number = 1;
    loop {
        let mut name = start.clone();
        name.push(COPY);
        if number > 1 {
            name.push(number.to_string());
        }
        let copy = path.with_file_name(name);
        match options.open(&copy) {
            Ok(file) => return Ok((copy, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => number += 1,
            // The file's own name can be as long as a name can be.
            Err(err)
                if err.kind() == ErrorKind::InvalidFilename && !start.is_empty() =>
            {
                start = OsString::new();
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use lapce_rpc::disk::DiskStamp;

    use super::{KeptCopy, LARGE, read, stamp};

    /// Sessions store it, so a later Lapce has to come to the same one.
    #[test]
    fn the_stamp_of_a_known_text() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::write(&path, "alpha\n").unwrap();
        let known = r#"{"bytes":"b6a98d9ce9a2d9149288fa3df42d377c3e42737afdcdaf714e33c0a100b51060"}"#;
        assert_eq!(
            serde_json::to_string(&stamp(&path).unwrap()).unwrap(),
            known
        );
        assert_eq!(read(&path).unwrap().stamp, stamp(&path).unwrap());
        let gone = stamp(&folder.path().join("b.txt")).unwrap();
        assert_eq!(serde_json::to_string(&gone).unwrap(), r#""no_file""#);
    }

    #[test]
    fn a_large_file_is_told_by_its_time_and_length() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(LARGE).unwrap();
        assert!(matches!(stamp(&path).unwrap(), DiskStamp::Bytes(_)));
        file.set_len(LARGE + 1).unwrap();
        let before = stamp(&path).unwrap();
        assert!(matches!(before, DiskStamp::Large { len, .. } if len == LARGE + 1));
        assert_eq!(read(&path).unwrap().stamp, before);
        file.set_len(LARGE + 2).unwrap();
        assert_ne!(stamp(&path).unwrap(), before);
    }

    /// A folder can be opened and not read, as a file on a failing disk.
    #[cfg(unix)]
    #[test]
    fn a_copy_that_fails_leaves_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        std::fs::create_dir(&path).unwrap();
        assert!(KeptCopy::make(&path).is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
