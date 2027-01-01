//! The program that a terminal's keys go to.

use std::{fs::File, os::fd::AsRawFd, path::PathBuf};

use lapce_rpc::terminal::{ProgramKind, TerminalProgram};

use super::kind;

struct Process {
    started: u64,
    /// What it was called by, or its title.
    called: String,
    /// What is behind that. One that has given itself a title has none left.
    args: Vec<String>,
    file: PathBuf,
    folder: Option<PathBuf>,
    /// Whether it runs as the person who runs this one.
    is_ours: bool,
}

/// The process that leads the group in front in the terminal behind `terminal`. None if that has
/// ended, as the first of two in a pipe can, or if it cannot be read.
pub fn program(terminal: &File) -> Option<TerminalProgram> {
    // SAFETY: the file is open.
    let process = unsafe { libc::tcgetpgrp(terminal.as_raw_fd()) };
    if process <= 0 {
        return None;
    }
    let it = read(process)?;
    let (name, kind) = kind::kind_from_command(&it.called, &it.file, &it.args);
    let kind = match it.is_ours {
        true => kind,
        false => ProgramKind::LeadsElsewhere,
    };
    (!name.is_empty()).then_some(TerminalProgram {
        process: process as u32,
        started: it.started,
        name,
        kind,
        folder: it.folder,
        branch: None,
    })
}

/// The name and the arguments out of what is there for them. A title is put over the start of it,
/// with nothing behind.
fn split_called(mut words: impl Iterator<Item = String>) -> (String, Vec<String>) {
    let called = words.next().unwrap_or_default();
    let args: Vec<_> = words.collect();
    match args.iter().all(String::is_empty) {
        true => (called, Vec::new()),
        false => (called, args),
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// How many times one is read that becomes another program meanwhile.
const TRIES: usize = 10;

/// None if it has ended or is not to be read.
fn read(process: i32) -> Option<Process> {
    // Its file and its words are asked for one after the other, and can be those of two programs.
    (0..TRIES).find_map(|_| {
        let file = file_of(process);
        let it = read_with(process, file.clone())?;
        (file_of(process) == file).then_some(it)
    })
}

/// Empty for one of another person, which does not tell it.
#[cfg(target_os = "linux")]
fn file_of(process: i32) -> PathBuf {
    let file = std::fs::read_link(format!("/proc/{process}/exe"));
    let file = file.unwrap_or_default();
    let file = file.to_string_lossy();
    // It is replaced while it runs, as an update does.
    file.strip_suffix(" (deleted)").unwrap_or(&file).into()
}

#[cfg(target_os = "linux")]
fn read_with(process: i32, file: PathBuf) -> Option<Process> {
    let folder = PathBuf::from(format!("/proc/{process}"));
    let stat = std::fs::read(folder.join("stat")).ok()?;
    // The name before it can hold any character.
    let behind_name = stat.iter().rposition(|byte| *byte == b')')?;
    let stat = text(&stat[behind_name + 1..]);
    let mut fields = stat.split_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    let started = fields.nth(18)?.parse().ok()?;
    let status = std::fs::read(folder.join("status")).ok()?;
    let status = text(&status);
    let users = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    let user: u32 = users.split_whitespace().nth(1)?.parse().ok()?;
    let words = std::fs::read(folder.join("cmdline")).ok()?;
    let words = words.strip_suffix(b"\0").unwrap_or(&words);
    let (called, args) = split_called(words.split(|byte| *byte == 0).map(text));
    Some(Process {
        started,
        called,
        args,
        file,
        // One of another person does not tell it.
        folder: std::fs::read_link(folder.join("cwd")).ok(),
        // SAFETY: it has no conditions.
        is_ours: user == unsafe { libc::geteuid() },
    })
}

/// Empty if there is no such process.
#[cfg(target_os = "macos")]
fn file_of(process: i32) -> PathBuf {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let mut file = vec![0; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `file` has the length that is given.
    let len = unsafe {
        libc::proc_pidpath(process, file.as_mut_ptr().cast(), file.len() as u32)
    };
    let file = file.get(..len.max(0) as usize).unwrap_or_default();
    OsStr::from_bytes(file).into()
}

#[cfg(target_os = "macos")]
fn read_with(process: i32, file: PathBuf) -> Option<Process> {
    use std::{ffi::OsStr, mem::MaybeUninit, os::unix::ffi::OsStrExt};

    /// # Safety
    ///
    /// `T` is what `flavor` gives, a C struct for which all zeros are a value.
    unsafe fn info<T>(process: i32, flavor: i32) -> std::io::Result<T> {
        let mut info = MaybeUninit::<T>::zeroed();
        let size = size_of::<T>() as i32;
        // SAFETY: `info` has the size that is given.
        unsafe {
            let info = info.as_mut_ptr().cast();
            if libc::proc_pidinfo(process, flavor, 0, info, size) != size {
                return Err(std::io::Error::last_os_error());
            }
        }
        // SAFETY: it is filled, and was zeros before.
        Ok(unsafe { info.assume_init() })
    }

    // SAFETY: the flavor gives this struct.
    let about: libc::proc_bsdinfo =
        match unsafe { info(process, libc::PROC_PIDTBSDINFO) } {
            Ok(about) => about,
            // It says nothing of a process of another person but the file.
            Err(err)
                if err.raw_os_error() == Some(libc::EPERM)
                    && !file.as_os_str().is_empty() =>
            {
                return Some(Process {
                    started: 0,
                    called: String::new(),
                    args: Vec::new(),
                    file,
                    folder: None,
                    is_ours: false,
                });
            }
            Err(_) => return None,
        };
    if about.pbi_status == libc::SZOMB {
        return None;
    }
    // SAFETY: the flavor gives this struct.
    let folders: Option<libc::proc_vnodepathinfo> =
        unsafe { info(process, libc::PROC_PIDVNODEPATHINFO) }.ok();
    let folder = folders.and_then(|folders| {
        let path = folders.pvi_cdir.vip_path;
        let path = path.as_flattened().iter().map(|byte| *byte as u8);
        let path: Vec<u8> = path.take_while(|byte| *byte != 0).collect();
        (!path.is_empty()).then(|| OsStr::from_bytes(&path).into())
    });
    let (called, args) = split_called(words(process).into_iter());
    Some(Process {
        started: about.pbi_start_tvsec * 1_000_000 + about.pbi_start_tvusec,
        called,
        args,
        file,
        folder,
        // SAFETY: it has no conditions.
        is_ours: about.pbi_uid == unsafe { libc::geteuid() },
    })
}

/// What a process was called by, and its arguments.
#[cfg(target_os = "macos")]
fn words(process: i32) -> Vec<String> {
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, process];
    let mut longest: libc::c_int = 0;
    let mut size = size_of_val(&longest);
    let mut of_longest = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: each length is that of what it is given with.
    let bytes = unsafe {
        if libc::sysctl(
            of_longest.as_mut_ptr(),
            of_longest.len() as u32,
            (&raw mut longest).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return Vec::new();
        }
        let mut bytes = vec![0u8; longest as usize];
        let mut size = bytes.len();
        if libc::sysctl(
            name.as_mut_ptr(),
            name.len() as u32,
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return Vec::new();
        }
        bytes.truncate(size);
        bytes
    };
    // The number of the words, the program's file, zeros, and then the words.
    let Some((count, rest)) = bytes.split_first_chunk() else {
        return Vec::new();
    };
    let count = i32::from_ne_bytes(*count).max(0) as usize;
    let file = rest.iter().position(|byte| *byte == 0);
    let rest = &rest[file.unwrap_or(rest.len())..];
    let start = rest.iter().position(|byte| *byte != 0);
    let rest = &rest[start.unwrap_or(rest.len())..];
    rest.split(|byte| *byte == 0)
        .take(count)
        .map(text)
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn file_of(_process: i32) -> PathBuf {
    PathBuf::new()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read_with(_process: i32, _file: PathBuf) -> Option<Process> {
    None
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use std::{
        collections::HashSet,
        path::Path,
        process::Command,
        time::{Duration, Instant},
    };

    use lapce_core::process::Start;

    /// The kernel of macOS gives the environment right behind them, but not that of a program of
    /// the system.
    #[test]
    fn the_arguments_of_a_process_are_told_without_its_environment() {
        assert!(std::env::vars_os().next().is_some());
        let own = super::read(std::process::id() as i32).unwrap();
        let mut words = std::env::args();
        assert_eq!(own.called, words.next().unwrap());
        assert_eq!(own.args, words.collect::<Vec<_>>());
    }

    #[test]
    fn a_program_that_becomes_another_is_told_as_one_of_them() {
        let mut told = HashSet::new();
        let mut last = None;
        for _ in 0..300 {
            let mut child = Command::new("/bin/sh")
                .args(["-c", "exec sleep 100"])
                .start()
                .unwrap();
            let begun = Instant::now();
            let mut sleeps = 0;
            while sleeps < 3 && begun.elapsed() < Duration::from_secs(10) {
                if let Some(it) = super::read(child.id() as i32) {
                    sleeps += usize::from(it.called == "sleep");
                    last = Some(it.file.clone());
                    told.insert((it.called, it.file));
                }
            }
            child.kill().unwrap();
            child.wait().unwrap();
        }
        let sleep = last.unwrap();
        let shell = Path::new("/bin/sh").canonicalize().unwrap();
        for (called, file) in &told {
            match called.as_str() {
                "sleep" => assert_eq!(*file, sleep, "{told:?}"),
                // They can be one program that goes by its name.
                "/bin/sh" if shell != sleep => {
                    assert_ne!(*file, sleep, "{told:?}");
                }
                _ => {}
            }
        }
    }
}
