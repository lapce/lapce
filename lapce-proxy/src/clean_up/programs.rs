//! In which folders programs run.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::ops::RangeInclusive;
use std::{fs::Metadata, path::Path};

/// A folder by its disk and its number there. It has others than its name: in a container, and after
/// it was moved.
type Folder = (u64, u64);

#[cfg(unix)]
fn folder_of(of: &Metadata) -> Option<Folder> {
    use std::os::unix::fs::MetadataExt;

    Some((of.dev(), of.ino()))
}

/// Windows does not tell in which folder a program runs.
#[cfg(not(unix))]
fn folder_of(_: &Metadata) -> Option<Folder> {
    None
}

#[derive(Clone, Default)]
pub(super) struct Programs {
    /// Of each its working folder and those above, with its name.
    running: Vec<(Vec<Folder>, String)>,
    /// Whether some that a person can have started do not tell theirs.
    pub(super) are_hidden: bool,
}

impl Programs {
    pub(super) fn running_in(&self, folder: &Path) -> Option<&str> {
        let folder = folder_of(&std::fs::metadata(folder).ok()?)?;
        let mut all = self.running.iter();
        let found = all.find(|(folders, _)| folders.contains(&folder))?;
        Some(&found.1)
    }

    #[cfg(all(test, unix))]
    pub(super) fn run(&mut self, folder: &Path, name: &str) {
        let folders = folder.ancestors().filter_map(|of| {
            folder_of(&std::fs::metadata(of).expect("the folder is there"))
        });
        self.running.push((folders.collect(), name.to_string()));
    }
}

/// Which numbers are those of persons.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn persons() -> RangeInclusive<u32> {
    match cfg!(target_os = "macos") {
        // The last but one is that of nobody.
        true => 501..=u32::MAX - 2,
        false => {
            let set = std::fs::read_to_string("/etc/login.defs");
            persons_by(&set.unwrap_or_default())
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn persons_by(login_defs: &str) -> RangeInclusive<u32> {
    let set = |name: &str| {
        let lines = login_defs.lines().rev();
        let mut lines = lines.map(|line| line.split_whitespace());
        lines.find_map(|mut words| {
            (words.next() == Some(name)).then(|| words.next()?.parse().ok())?
        })
    };
    set("UID_MIN").unwrap_or(1_000)..=set("UID_MAX").unwrap_or(60_000)
}

/// Root's and those of services never tell theirs, and are on each machine. One that a person has
/// started as root has the shell that it was started from above it.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn is_of_another_person(user: u32, persons: &RangeInclusive<u32>) -> bool {
    // SAFETY: it has no conditions.
    let own = unsafe { libc::getuid() };
    user != own && persons.contains(&user)
}

#[cfg(target_os = "linux")]
pub(super) fn all() -> Programs {
    those_of(Path::new("/"))
}

#[cfg(target_os = "linux")]
fn those_of(root: &Path) -> Programs {
    use std::{fs, io, io::ErrorKind, os::unix::fs::MetadataExt, path::PathBuf};

    /// By the system's own way up, as the name can be that of another folder here.
    fn with_those_above(folder: PathBuf) -> io::Result<Vec<Folder>> {
        let mut folders = Vec::new();
        let mut at = folder;
        loop {
            let of = folder_of(&fs::metadata(&at)?);
            // The folder above the root is itself.
            if of.is_none() || of == folders.last().copied() {
                return Ok(folders);
            }
            folders.extend(of);
            at.push("..");
        }
    }

    let persons = persons();
    let mut programs = Programs {
        // The first is there for all to see, unless each sees its own alone.
        are_hidden: root.join(".flatpak-info").exists()
            || !root.join("proc/1").exists(),
        ..Programs::default()
    };
    let Ok(all) = fs::read_dir(root.join("proc")) else {
        programs.are_hidden = true;
        return programs;
    };
    for entry in all.flatten() {
        let is_process = |name: &str| name.bytes().all(|of| of.is_ascii_digit());
        if !entry.file_name().to_str().is_some_and(is_process) {
            continue;
        }
        let process = entry.path();
        match with_those_above(process.join("cwd")) {
            Ok(folders) => {
                let name = fs::read_to_string(process.join("comm"));
                let name = name.unwrap_or_default().trim_end().to_string();
                programs.running.push((folders, name));
            }
            // It has ended, or is the kernel's own.
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(_) => {
                // What is in the folder is not for all to read, but whose it is.
                let user = entry.metadata().map(|of| of.uid());
                programs.are_hidden |=
                    user.is_ok_and(|of| is_of_another_person(of, &persons));
            }
        }
    }
    programs
}

#[cfg(target_os = "macos")]
pub(super) fn all() -> Programs {
    use std::{
        ffi::OsStr, mem::MaybeUninit, os::unix::ffi::OsStrExt, path::PathBuf,
    };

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
    let persons = persons();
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
            // The way up is by the name, which is the one that it has now.
            let own = folders.pvi_cdir.vip_vi.vi_stat;
            let own = (own.vst_dev as u64, own.vst_ino);
            let above = folder.ancestors().skip(1);
            let above =
                above.filter_map(|of| folder_of(&std::fs::metadata(of).ok()?));
            programs
                .running
                .push(([own].into_iter().chain(above).collect(), name));
            continue;
        }
        // SAFETY: the flavor gives this struct, for processes of all users.
        let about: Option<libc::proc_bsdshortinfo> =
            unsafe { info(process, libc::PROC_PIDT_SHORTBSDINFO) };
        programs.are_hidden |= about
            .is_some_and(|about| is_of_another_person(about.pbsi_ruid, &persons));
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

    use super::{all, persons_by};

    #[test]
    fn who_is_a_person_is_as_the_machine_has_it() {
        assert_eq!(persons_by(""), 1_000..=60_000);
        let set =
            "# UID_MIN 1\nUID_MIN\t\t 500 # as before\nSYS_UID_MAX 499\nUID_MAX x\n";
        assert_eq!(persons_by(set), 500..=60_000);
        let twice = "UID_MAX 70000\nUID_MIN 2\nUID_MIN 3";
        assert_eq!(persons_by(twice), 3..=70_000);
    }

    /// As with "hidepid", and in a sandbox.
    #[cfg(target_os = "linux")]
    #[test]
    fn programs_that_are_not_told_of_are_hidden() {
        use std::{fs, os::unix::fs as unix};

        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        assert!(super::those_of(root).are_hidden);
        fs::create_dir(root.join("proc")).unwrap();
        assert!(super::those_of(root).are_hidden);
        fs::create_dir(root.join("proc/1")).unwrap();
        assert!(!super::those_of(root).are_hidden);
        fs::write(root.join(".flatpak-info"), "").unwrap();
        assert!(super::those_of(root).are_hidden);
        fs::remove_file(root.join(".flatpak-info")).unwrap();

        // It tells neither its folder nor its user.
        let other = root.join("proc/77");
        fs::create_dir(&other).unwrap();
        unix::symlink("cwd", other.join("cwd")).unwrap();
        assert!(!super::those_of(root).are_hidden, "one's own");
        // SAFETY: it has no conditions.
        if unsafe { libc::getuid() } != 0 {
            // Root alone can give it to another.
            return;
        }
        let person = *super::persons().start() + 1;
        unix::chown(&other, Some(person), None).unwrap();
        assert!(super::those_of(root).are_hidden);
        unix::chown(&other, Some(1), None).unwrap();
        assert!(!super::those_of(root).are_hidden, "of a service");
    }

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
        // It can have the name of this one for a moment more.
        let mut programs = all();
        for _ in 0..500 {
            if programs.running_in(&inner) == Some("cat") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            programs = all();
        }
        for of in [&root, &root.join("a"), &inner] {
            assert_eq!(programs.running_in(of), Some("cat"), "{}", of.display());
        }
        assert_eq!(programs.running_in(&beside), None);
        // By another name of the same, as after a move.
        std::fs::rename(root.join("a"), &beside).unwrap();
        for of in [&beside, &beside.join("b")] {
            assert_eq!(programs.running_in(of), Some("cat"), "{}", of.display());
            assert_eq!(all().running_in(of), Some("cat"), "{}", of.display());
        }
        drop(cat.stdin.take());
        cat.wait().unwrap();
        assert_eq!(all().running_in(&root), None);
    }
}
