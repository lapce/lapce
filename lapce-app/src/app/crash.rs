//! What a panic leaves behind: a file in the logs directory and a notice.

use std::{
    fmt::Write as _,
    io::Write as _,
    panic::PanicHookInfo,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use backtrace::Backtrace;
use chrono::{DateTime, Utc};
use lapce_core::meta;

use crate::tracing::*;

/// How many panics of one run its crash file takes.
const MAX_REPORTS: usize = 20;
/// How many crash files the logs directory keeps.
const MAX_FILES: usize = 10;
/// How many characters of the message the notice shows.
const NOTICE_CHARS: usize = 300;

/// Has every later panic of this process write a crash file in `logs`, and the first one show a
/// notice if `notice` is set.
pub fn install(logs: Option<PathBuf>, notice: bool) {
    let default = std::panic::take_hook();
    let crashes = Crashes {
        logs,
        file: OnceLock::new(),
        reports: AtomicUsize::new(0),
        notice: AtomicBool::new(notice),
        #[cfg(windows)]
        main_thread: std::thread::current().id(),
    };
    std::panic::set_hook(Box::new(move |info| {
        crashes.panicked(info, &default);
    }));
}

struct Crashes {
    logs: Option<PathBuf>,
    /// This run's crash file, named at its first panic.
    file: OnceLock<PathBuf>,
    reports: AtomicUsize,
    /// Whether the next panic shows a notice.
    notice: AtomicBool,
    #[cfg(windows)]
    main_thread: std::thread::ThreadId,
}

impl Crashes {
    // A panic in here aborts the process, and a lock this thread already holds would hang it. The
    // file comes first: what follows it may be lost.
    fn panicked(
        &self,
        info: &PanicHookInfo<'_>,
        default: &dyn Fn(&PanicHookInfo<'_>),
    ) {
        let message = message(info);
        if self.reports.fetch_add(1, Ordering::Relaxed) >= MAX_REPORTS {
            default(info);
            return;
        }
        let now = DateTime::<Utc>::from(SystemTime::now());
        let report = report(info, message, now);
        let written = self.write(&report, now);
        default(info);
        match &written {
            Ok(file) => trace!(
                target: "lapce_app::panic_hook",
                TraceLevel::ERROR,
                "panicked: {message} | {}",
                file.display(),
            ),
            Err(why) => {
                let _ =
                    writeln!(std::io::stderr(), "no crash file: {why}\n{report}");
                trace!(
                    target: "lapce_app::panic_hook",
                    TraceLevel::ERROR,
                    "panicked: {message} | no crash file: {why}",
                );
            }
        }
        if self.notice.swap(false, Ordering::Relaxed) {
            self.show(&notice(message, written.ok()));
        }
    }

    /// Adds `report` to this run's crash file in one write, so that two threads' reports do not
    /// mix.
    fn write(&self, report: &str, now: DateTime<Utc>) -> std::io::Result<&Path> {
        let logs = self
            .logs
            .as_deref()
            .ok_or_else(|| std::io::Error::other("no logs directory"))?;
        let path = self
            .file
            .get_or_init(|| logs.join(file_name(now, std::process::id())));
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        file.write_all(report.as_bytes())?;
        let _ = file.sync_data();
        remove_old(logs, path);
        Ok(path)
    }

    fn show(&self, text: &str) {
        #[cfg(any(feature = "test-support", feature = "automation"))]
        if let Some(file) = std::env::var_os(testing::NOTICE_VAR) {
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .and_then(|mut file| writeln!(file, "{NOTICE_TITLE}\n{text}"));
            return;
        }
        #[cfg(windows)]
        {
            let text = text.to_string();
            // A message box runs its thread's window procedures, which on the main thread are
            // Lapce's own.
            let shown = std::thread::Builder::new()
                .name("CrashNotice".to_owned())
                .spawn(move || super::logging::error_modal(NOTICE_TITLE, &text));
            // The box goes when the process ends, which a panic on the main thread may lead to.
            if let Ok(shown) = shown
                && std::thread::current().id() == self.main_thread
            {
                let _ = shown.join();
            }
        }
        #[cfg(target_os = "macos")]
        display_notice(NOTICE_TITLE, text);
        #[cfg(all(unix, not(target_os = "macos")))]
        super::logging::error_notification(NOTICE_TITLE, text);
    }
}

const NOTICE_TITLE: &str = "Lapce hit an error";

fn notice(message: &str, file: Option<&Path>) -> String {
    let mut text: String = message.chars().take(NOTICE_CHARS).collect();
    if text.len() < message.len() {
        text.push_str("...");
    }
    if let Some(file) = file {
        let _ = write!(text, "\n\nDetails: {}", file.display());
    }
    text
}

fn message<'a>(info: &'a PanicHookInfo<'_>) -> &'a str {
    let payload = info.payload();
    if let Some(message) = payload.downcast_ref::<&'static str>() {
        message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message
    } else {
        "<the panic's payload is not text>"
    }
}

fn report(info: &PanicHookInfo<'_>, message: &str, now: DateTime<Utc>) -> String {
    let thread = std::thread::current();
    let mut report = String::new();
    let _ = writeln!(
        report,
        "The message can quote text from an open file: read it before you post it.\n\
         Lapce {} for {}\nTime: {}\nThread: {}\nMessage: {message}",
        meta::VERSION,
        meta::TARGET,
        now.format("%Y-%m-%d %H:%M:%S%.3f UTC"),
        thread.name().unwrap_or("<unnamed>"),
    );
    if let Some(at) = info.location() {
        let _ = writeln!(report, "At: {}:{}:{}", at.file(), at.line(), at.column());
    }
    report.push_str("Backtrace:\n");
    write_frames(&mut report, &Backtrace::new());
    report.push('\n');
    report
}

/// Each frame's address from the start of the program or library it is in, which a build's debug
/// information turns into names and lines where the program itself cannot, then what the program
/// can name.
fn write_frames(report: &mut String, backtrace: &Backtrace) {
    for (i, frame) in backtrace.frames().iter().enumerate() {
        // A frame holds where its call returns to, which can be in the next line or function.
        let address = (frame.ip() as usize).saturating_sub(1);
        let _ = match module_of(address) {
            Some((module, start)) => {
                writeln!(report, "{i:4}: {module}+{:#x}", address - start)
            }
            None => writeln!(report, "{i:4}: {address:#x}"),
        };
        for symbol in frame.symbols() {
            if let Some(name) = symbol.name() {
                let _ = writeln!(report, "      {name:#}");
            }
            if let (Some(file), Some(line)) = (symbol.filename(), symbol.lineno()) {
                let _ = writeln!(report, "          at {}:{line}", file.display());
            }
        }
    }
}

/// The file name of the program or library that has `address`, and where it starts.
#[cfg(unix)]
fn module_of(address: usize) -> Option<(String, usize)> {
    let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
    // SAFETY: dladdr takes any address, and fills `info` in when it returns other than 0.
    let info = unsafe {
        if libc::dladdr(address as *const _, info.as_mut_ptr()) == 0 {
            return None;
        }
        info.assume_init()
    };
    if info.dli_fname.is_null() {
        return None;
    }
    // SAFETY: a name that is not null is a C string that lives as long as its module, whose code
    // is on this thread's stack.
    let name = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) };
    Some((
        file_name_of(&name.to_string_lossy()),
        info.dli_fbase as usize,
    ))
}

/// The file name of the program or library that has `address`, and where it starts.
#[cfg(windows)]
fn module_of(address: usize) -> Option<(String, usize)> {
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    let mut module = std::ptr::null_mut();
    let mut name = [0u16; 1024];
    // SAFETY: with FROM_ADDRESS any address is taken, and `module` is written on success. The
    // name's length is that of the buffer.
    let len = unsafe {
        let found = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        );
        if found == 0 {
            return None;
        }
        GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32)
    };
    let name = String::from_utf16_lossy(name.get(..len as usize)?);
    Some((file_name_of(&name), module as usize))
}

fn file_name_of(path: &str) -> String {
    let name = Path::new(path).file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// In UTC, so that the names sort by age whatever the time zone does.
fn file_name(now: DateTime<Utc>, pid: u32) -> String {
    format!("crash-{}-{pid}.log", now.format("%Y%m%d-%H%M%S"))
}

fn is_file_name(name: &str) -> bool {
    let digits = |part: &str, len: Option<usize>| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && len.is_none_or(|len| part.len() == len)
    };
    name.strip_prefix("crash-")
        .and_then(|name| name.strip_suffix(".log"))
        .map(|name| name.split('-').collect::<Vec<_>>())
        .is_some_and(|parts| {
            matches!(parts[..], [date, time, pid]
                if digits(date, Some(8)) && digits(time, Some(6)) && digits(pid, None))
        })
}

/// Removes all but the newest crash files in `logs`. `current` stays, whatever the clock said
/// when the others were named.
fn remove_old(logs: &Path, current: &Path) {
    let Ok(entries) = std::fs::read_dir(logs) else {
        return;
    };
    let mut others: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(is_file_name))
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| path != current)
        .collect();
    others.sort_unstable();
    let excess = (others.len() + 1).saturating_sub(MAX_FILES);
    for path in others.iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// A notice another process shows, so it stays when this one ends.
#[cfg(target_os = "macos")]
fn display_notice(title: &str, text: &str) {
    use std::ptr::null;

    use core_foundation_sys::{
        base::{CFRelease, kCFAllocatorDefault},
        string::{CFStringCreateWithBytes, CFStringRef, kCFStringEncodingUTF8},
        user_notification::{
            CFUserNotificationDisplayNotice, kCFUserNotificationStopAlertLevel,
        },
    };

    fn string(text: &str) -> CFStringRef {
        // SAFETY: the pointer and length are those of `text`, which is UTF-8 and is copied.
        unsafe {
            CFStringCreateWithBytes(
                kCFAllocatorDefault,
                text.as_ptr(),
                text.len() as _,
                kCFStringEncodingUTF8,
                0,
            )
        }
    }

    let (title, text) = (string(title), string(text));
    if title.is_null() || text.is_null() {
        return;
    }
    // SAFETY: both strings are live until released here, once each, and every other pointer may
    // be null.
    unsafe {
        CFUserNotificationDisplayNotice(
            0.0,
            kCFUserNotificationStopAlertLevel,
            null(),
            null(),
            null(),
            title,
            text,
            null(),
        );
        CFRelease(title.cast());
        CFRelease(text.cast());
    }
}

/// Panics on request, for tests of a crash.
#[cfg(any(feature = "test-support", feature = "automation"))]
pub mod testing {
    /// Names how Lapce panics as it starts.
    pub const PANIC_VAR: &str = "LAPCE_TEST_PANIC";
    /// An address from a crash file, whose function's name Lapce prints as it starts.
    pub const NAME_VAR: &str = "LAPCE_TEST_NAME_ADDRESS";
    /// Names a file that takes the notice in place of the screen.
    pub const NOTICE_VAR: &str = "LAPCE_TEST_NOTICE";

    /// Panics as [`PANIC_VAR`] says. Returns whether Lapce is to end here.
    pub fn panic_on_request() -> bool {
        if let Ok(offset) = std::env::var(NAME_VAR) {
            print_name(&offset);
            return true;
        }
        let Ok(how) = std::env::var(PANIC_VAR) else {
            return false;
        };
        match how.as_str() {
            "no panic" => {}
            "str" => panics_with_a_str(),
            "string" => panics_with_a_string(7),
            "value" => std::panic::panic_any(7),
            "cannot unwind" => cannot_unwind(),
            "two threads" => {
                let start = std::sync::Arc::new(std::sync::Barrier::new(2));
                let threads = [1, 2].map(|n| {
                    let start = start.clone();
                    std::thread::spawn(move || {
                        start.wait();
                        panics_with_a_string(n)
                    })
                });
                for thread in threads {
                    let _ = thread.join();
                }
            }
            "21 times" => {
                for n in 1..=21 {
                    let _ =
                        std::thread::spawn(move || panics_with_a_string(n)).join();
                }
            }
            how => unreachable!("{PANIC_VAR}={how}"),
        }
        true
    }

    fn print_name(offset: &str) {
        let offset = usize::from_str_radix(offset.trim_start_matches("0x"), 16)
            .expect("an address");
        let (_, start) = super::module_of(panic_on_request as fn() -> bool as usize)
            .expect("Lapce's own start");
        backtrace::resolve((start + offset) as *mut _, |symbol| {
            println!("{:#}", symbol.name().expect("a name"));
        });
    }

    #[inline(never)]
    fn panics_with_a_str() {
        panic!("a test's panic");
    }

    #[inline(never)]
    fn panics_with_a_string(n: usize) {
        panic!("a test's panic, number {n}.");
    }

    #[inline(never)]
    extern "C" fn cannot_unwind() {
        panics_with_a_str();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_crash_files_own_name_is_one() {
        let now = DateTime::from_timestamp(1_798_000_000, 0).unwrap();
        assert!(is_file_name(&file_name(now, 1)));
        for name in [
            "crash-notes.log",
            "crash-20261224-113058.log",
            "crash-20261224-113058-.log",
            "crash-20261224-113058-1.log.bak",
            "crash-20261224-113058-1-2.log",
            "crash-2026122-1130580-1.log",
            "lapce.2026-12-24.log",
        ] {
            assert!(!is_file_name(name), "{name}");
        }
    }

    #[test]
    fn a_notice_cuts_a_long_message_between_characters() {
        let text = notice(&"\u{e9}".repeat(1000), Some(Path::new("/l/c.log")));
        let shown = "\u{e9}".repeat(NOTICE_CHARS);
        assert_eq!(text, format!("{shown}...\n\nDetails: /l/c.log"));
        assert_eq!(notice("short", None), "short");
    }
}
