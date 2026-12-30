//! In which folders programs run.

use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Programs {
    /// The working folder of each, with its name.
    pub(super) folders: Vec<(PathBuf, String)>,
    /// Whether some that a person can have started do not tell theirs.
    pub(super) are_hidden: bool,
}

impl Programs {
    pub(super) fn running_in(&self, folder: &Path) -> Option<&str> {
        let mut all = self.folders.iter();
        let found = all.find(|(of, _)| of.starts_with(folder))?;
        Some(&found.1)
    }
}

/// Root's and those of services never tell theirs, and are on each machine. One that a person has
/// started as root has the shell that it was started from above it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn is_of_another_person(user: u32) -> bool {
    let persons = if cfg!(target_os = "macos") {
        501
    } else {
        1_000
    };
    // SAFETY: it has no conditions.
    let own = unsafe { libc::getuid() };
    user != own && (persons..60_000).contains(&user)
}

#[cfg(target_os = "linux")]
pub(super) fn all() -> Programs {
    use std::{fs, io::ErrorKind};

    let mut programs = Programs::default();
    let Ok(all) = fs::read_dir("/proc") else {
        programs.are_hidden = true;
        return programs;
    };
    for entry in all.flatten() {
        let is_process = |name: &str| name.bytes().all(|of| of.is_ascii_digit());
        if !entry.file_name().to_str().is_some_and(is_process) {
            continue;
        }
        let process = entry.path();
        match fs::read_link(process.join("cwd")) {
            Ok(folder) => {
                let name = fs::read_to_string(process.join("comm"));
                let name = name.unwrap_or_default().trim_end().to_string();
                programs.folders.push((folder, name));
            }
            // It has ended, or is the kernel's own.
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(_) => {
                let status = fs::read_to_string(process.join("status"));
                let user = status.unwrap_or_default().lines().find_map(|line| {
                    let users = line.strip_prefix("Uid:")?;
                    users.split_whitespace().next()?.parse().ok()
                });
                programs.are_hidden |= user.is_some_and(is_of_another_person);
            }
        }
    }
    programs
}

#[cfg(target_os = "macos")]
pub(super) fn all() -> Programs {
    use std::{ffi::OsStr, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    /// # Safety
    ///
    /// `T` is what `flavor` gives, a C struct for which all zeros are a value.
    unsafe fn info<T>(process: i32, flavor: i32) -> Option<T> {
        let mut info = MaybeUninit::<T>::zeroed();
        let size = size_of::<T>() as i32;
        // SAFETY: `info` has the size that is given.
        let filled = unsafe {
            libc::proc_pidinfo(process, flavor, 0, info.as_mut_ptr().cast(), size)
        };
        // SAFETY: it is filled, and was zeros before.
        (filled == size).then(|| unsafe { info.assume_init() })
    }

    fn text(bytes: &[u8]) -> &[u8] {
        bytes.split(|byte| *byte == 0).next().unwrap_or_default()
    }

    let mut processes = vec![0_i32; 1_024];
    loop {
        let size = size_of_val(&processes[..]) as i32;
        // SAFETY: `processes` has the size that is given.
        let count =
            unsafe { libc::proc_listallpids(processes.as_mut_ptr().cast(), size) };
        match usize::try_from(count) {
            Ok(count) if count > 0 && count < processes.len() => {
                processes.truncate(count);
                break;
            }
            Ok(count) if count > 0 => processes.resize(processes.len() * 2, 0),
            _ => {
                return Programs {
                    are_hidden: true,
                    ..Programs::default()
                };
            }
        }
    }
    let mut programs = Programs::default();
    for process in processes {
        // SAFETY: the flavor gives this struct.
        let folders: Option<libc::proc_vnodepathinfo> =
            unsafe { info(process, libc::PROC_PIDVNODEPATHINFO) };
        if let Some(folders) = folders {
            let path = folders.pvi_cdir.vip_path;
            let path: Vec<u8> =
                path.as_flattened().iter().map(|byte| *byte as u8).collect();
            let mut name = [0_u8; 256];
            // SAFETY: `name` has the length that is given.
            unsafe {
                let len = name.len() as u32;
                libc::proc_name(process, name.as_mut_ptr().cast(), len)
            };
            let folder = PathBuf::from(OsStr::from_bytes(text(&path)));
            let name = String::from_utf8_lossy(text(&name)).into_owned();
            programs.folders.push((folder, name));
            continue;
        }
        // SAFETY: the flavor gives this struct, for processes of all users.
        let about: Option<libc::proc_bsdshortinfo> =
            unsafe { info(process, libc::PROC_PIDT_SHORTBSDINFO) };
        programs.are_hidden |=
            about.is_some_and(|about| is_of_another_person(about.pbsi_ruid));
    }
    programs
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn all() -> Programs {
    Programs {
        are_hidden: true,
        ..Programs::default()
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use std::process::{Command, Stdio};

    use lapce_core::process::Start;

    use super::all;

    #[test]
    fn a_program_is_seen_in_its_folder_and_in_those_above() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let [inner, beside] = ["a/b", "a-b"].map(|name| root.join(name));
        std::fs::create_dir_all(&inner).unwrap();
        assert_eq!(all().running_in(&root), None);
        let mut cat = Command::new("cat")
            .current_dir(&inner)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .start()
            .unwrap();
        let programs = all();
        for of in [&root, &root.join("a"), &inner] {
            assert_eq!(programs.running_in(of), Some("cat"), "{}", of.display());
        }
        assert_eq!(programs.running_in(&beside), None);
        drop(cat.stdin.take());
        cat.wait().unwrap();
        assert_eq!(all().running_in(&root), None);
    }
}
