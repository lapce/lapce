//! What a panic leaves behind: a file in the logs directory and a notice.

use std::{
    ffi::c_void,
    fmt::Write as _,
    io::Write as _,
    panic::PanicHookInfo,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, AtomicUsize, Ordering},
    },
    thread::Thread,
    time::SystemTime,
};

use backtrace::{Backtrace, SymbolName};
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
/// notice if `notice` is set. Call it on the main thread.
pub fn install(logs: Option<PathBuf>, notice: bool) {
    let default = std::panic::take_hook();
    let crashes = Crashes {
        logs,
        file: OnceLock::new(),
        reports: AtomicUsize::new(0),
        notice: Arc::new(Notice::new(notice)),
    };
    std::panic::set_hook(Box::new(move |info| {
        if lapce_core::panics::is_expected() {
            trace!(TraceLevel::ERROR, "{info}");
            return;
        }
        crashes.panicked(info, &default);
        crashes.notice.wait_on_main_thread();
    }));
}

/// Has Lapce go on after a panic of one of its jobs on rayon's threads, which would abort it. The
/// panic's own report is made by then. Call it before the first job.
pub fn go_on_after_a_jobs_panic() {
    let pool = rayon::ThreadPoolBuilder::new().panic_handler(|_| {});
    if let Err(err) = pool.build_global() {
        trace!(TraceLevel::ERROR, "a job's panic will end Lapce: {err}");
    }
}

struct Crashes {
    logs: Option<PathBuf>,
    /// This run's crash file, named at its first panic.
    file: OnceLock<PathBuf>,
    reports: AtomicUsize,
    notice: Arc<Notice>,
}

/// The one notice of a run.
struct Notice {
    state: AtomicU8,
    main_thread: Thread,
}

impl Notice {
    const WANTED: u8 = 0;
    const UP: u8 = 1;
    const OVER: u8 = 2;

    fn new(wanted: bool) -> Self {
        Self {
            state: AtomicU8::new(if wanted { Self::WANTED } else { Self::OVER }),
            main_thread: std::thread::current(),
        }
    }

    /// The notice to show, for the first who asks.
    fn take(self: &Arc<Self>) -> Option<NoticeUp> {
        self.state
            .compare_exchange(
                Self::WANTED,
                Self::UP,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .ok()
            .map(|_| NoticeUp(self.clone()))
    }

    /// The process can end after a panic on the main thread, and a notice that is up goes with
    /// it, whichever thread's panic it is about.
    fn wait_on_main_thread(&self) {
        if std::thread::current().id() == self.main_thread.id() {
            while self.state.load(Ordering::Acquire) == Self::UP {
                std::thread::park();
            }
        }
    }
}

/// The notice is over when this is dropped.
struct NoticeUp(Arc<Notice>);

impl Drop for NoticeUp {
    fn drop(&mut self) {
        self.0.state.store(Notice::OVER, Ordering::Release);
        self.0.main_thread.unpark();
    }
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
        if let Some(up) = self.notice.take() {
            show(&notice(message, written.ok()), up);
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
}

fn show(text: &str, up: NoticeUp) {
    #[cfg(any(feature = "test-support", feature = "automation"))]
    if let Some(file) = std::env::var_os(testing::NOTICE_VAR) {
        let text = format!("{NOTICE_TITLE}\n{text}\n");
        if testing::notice_takes_time() {
            std::thread::spawn(move || {
                let _up = up;
                std::thread::sleep(std::time::Duration::from_millis(500));
                testing::write_notice(&file, &text);
            });
        } else {
            testing::write_notice(&file, &text);
        }
        return;
    }
    #[cfg(windows)]
    {
        let text = text.to_string();
        // A message box runs its thread's window procedures, which on the main thread are
        // Lapce's own.
        let _ = std::thread::Builder::new()
            .name("CrashNotice".to_owned())
            .spawn(move || {
                let _up = up;
                super::logging::error_modal(NOTICE_TITLE, &text)
            });
    }
    #[cfg(unix)]
    {
        #[cfg(target_os = "macos")]
        display_notice(NOTICE_TITLE, text);
        #[cfg(not(target_os = "macos"))]
        super::logging::error_notification(NOTICE_TITLE, text);
        drop(up);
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
            let place = symbol.filename().zip(symbol.lineno());
            if let Some(name) = symbol.name() {
                let start = symbol.addr().filter(|_| place.is_none());
                let name = named(&name, start, address);
                let _ = writeln!(report, "      {name}");
            }
            if let Some((file, line)) = place {
                let _ = writeln!(report, "          at {}:{line}", file.display());
            }
        }
    }
}

/// `name`, and how far `address` is from `start`, where the symbol of that name starts. Without
/// debug information Windows names an address by the nearest public symbol before it, which can
/// be another function's: a long way from its start shows that.
fn named(
    name: &SymbolName<'_>,
    start: Option<*mut c_void>,
    address: usize,
) -> String {
    // Elsewhere what backtrace gives as the start is the address it was asked for.
    match start.filter(|_| cfg!(windows)) {
        Some(start) => with_offset(name, start as usize, address),
        None => format!("{name:#}"),
    }
}

fn with_offset(name: &SymbolName<'_>, start: usize, address: usize) -> String {
    match address.checked_sub(start) {
        Some(offset) => format!("{name:#}+{offset:#x}"),
        None => format!("{name:#}"),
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

    /// Whether the notice is up for a while, as a box is until it is answered.
    pub(super) fn notice_takes_time() -> bool {
        std::env::var(PANIC_VAR).is_ok_and(|how| how.ends_with("then main"))
    }

    pub(super) fn write_notice(file: &std::ffi::OsStr, text: &str) {
        use std::io::Write as _;

        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .and_then(|mut file| file.write_all(text.as_bytes()));
    }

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
            "21 times" => panic_on_threads(21),
            "1 thread, then main" => {
                panic_on_threads(1);
                panics_with_a_str();
            }
            "20 threads, then main" => {
                panic_on_threads(20);
                panics_with_a_str();
            }
            "a job" => {
                let (send, ended) = std::sync::mpsc::channel::<()>();
                rayon::spawn(move || {
                    // Goes as the job unwinds, and the panic's report is made by then.
                    let _send = send;
                    panics_with_a_string(1);
                });
                let _ = ended.recv();
                // Another one is still done.
                std::thread::sleep(std::time::Duration::from_millis(200));
                let (send, done) = std::sync::mpsc::channel();
                rayon::spawn(move || send.send(()).unwrap());
                done.recv().unwrap();
            }
            how => unreachable!("{PANIC_VAR}={how}"),
        }
        true
    }

    /// One after the other.
    fn panic_on_threads(count: usize) {
        for n in 1..=count {
            let _ = std::thread::spawn(move || panics_with_a_string(n)).join();
        }
    }

    fn print_name(offset: &str) {
        let offset = usize::from_str_radix(offset.trim_start_matches("0x"), 16)
            .expect("an address");
        let (_, start) = super::module_of(panic_on_request as fn() -> bool as usize)
            .expect("Lapce's own start");
        let address = start + offset;
        // It takes where a call returns to, and looks before that.
        backtrace::resolve((address + 1) as *mut _, |symbol| {
            let place = symbol.filename().zip(symbol.lineno());
            let start = symbol.addr().filter(|_| place.is_none());
            let name = symbol.name().expect("a name");
            println!("{}", super::named(&name, start, address));
        });
    }

    // Public, as are the other functions whose names a test looks for: Windows knows no other
    // names of a build without debug information.
    #[inline(never)]
    pub fn panics_with_a_str() {
        panic!("a test's panic");
    }

    #[inline(never)]
    pub fn panics_with_a_string(n: usize) {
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
    fn a_name_says_how_far_from_its_start_the_address_is() {
        let name = SymbolName::new(b"launch");
        assert_eq!(with_offset(&name, 0x1000, 0x11f3), "launch+0x1f3");
        assert_eq!(with_offset(&name, 0x1000, 0x1000), "launch+0x0");
        assert_eq!(with_offset(&name, 0x1001, 0x1000), "launch");
    }

    #[test]
    fn a_notice_cuts_a_long_message_between_characters() {
        let text = notice(&"\u{e9}".repeat(1000), Some(Path::new("/l/c.log")));
        let shown = "\u{e9}".repeat(NOTICE_CHARS);
        assert_eq!(text, format!("{shown}...\n\nDetails: /l/c.log"));
        assert_eq!(notice("short", None), "short");
    }
}
