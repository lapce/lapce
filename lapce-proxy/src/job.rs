//! What ends a program on Windows with all that it has started. The shell of git for Windows starts
//! a program by way of a process that ends at once, so what goes by the parents, as `taskkill /T`
//! does, does not find it.

use std::{
    io::{Error, Result},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command},
    ptr,
};

use lapce_core::process::Start;
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32,
            Thread32First, Thread32Next,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
        },
        Threading::{
            CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
        },
    },
};

/// What is in it runs on when this is dropped.
pub(crate) struct Job(OwnedHandle);

impl Job {
    /// Starts the command in a job of its own. `flags` are its creation flags, in place of those
    /// that it has. It runs outside of the job where Windows does not take it in.
    pub(crate) fn start(command: &mut Command, flags: u32) -> Result<(Child, Job)> {
        // SAFETY: neither attributes nor a name are given.
        let job = Job(unsafe { owned(CreateJobObjectW(ptr::null(), ptr::null())) }?);
        // Nothing that it starts can be outside of the job.
        let mut child = command.creation_flags(flags | CREATE_SUSPENDED).start()?;
        // A job with limits on windows, which a sandbox can have Lapce in, has none within it.
        if let Err(err) = job.take(&child) {
            tracing::error!("{err:?}");
        }
        match resume(child.id()) {
            Ok(()) => Ok((child, job)),
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(err)
            }
        }
    }

    fn take(&self, child: &Child) -> Result<()> {
        // SAFETY: both handles are open.
        match unsafe {
            AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle())
        } {
            0 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    }

    pub(crate) fn end(&self) -> Result<()> {
        // SAFETY: the handle is open.
        match unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } {
            0 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

/// # Safety
/// The handle is one that was just made, or none.
unsafe fn owned(handle: *mut core::ffi::c_void) -> Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(Error::last_os_error());
    }
    // SAFETY: it is open, and nothing else closes it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Lets a process run that was started suspended, and has one thread for that.
fn resume(process: u32) -> Result<()> {
    // SAFETY: each handle is checked; `entry` says its size.
    unsafe {
        let all = owned(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0))?;
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(all.as_raw_handle(), &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == process {
                let id = entry.th32ThreadID;
                let thread = owned(OpenThread(THREAD_SUSPEND_RESUME, 0, id))?;
                return match ResumeThread(thread.as_raw_handle()) {
                    u32::MAX => Err(Error::last_os_error()),
                    _ => Ok(()),
                };
            }
            more = Thread32Next(all.as_raw_handle(), &mut entry) != 0;
        }
    }
    Err(Error::other("a program that was started has no thread"))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    use lapce_core::process::Start;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW,
            Process32NextW, TH32CS_SNAPPROCESS,
        },
    };

    use super::Job;

    /// Each process that runs: its id, that of what started it, and its name.
    pub(crate) fn running() -> Vec<(u32, u32, String)> {
        let mut all = Vec::new();
        // SAFETY: the handle is checked, and closed once; `entry` says its size.
        unsafe {
            let shot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            assert_ne!(shot, INVALID_HANDLE_VALUE);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(shot, &mut entry) != 0;
            while more {
                let name = entry.szExeFile.split(|letter| *letter == 0).next();
                let name = String::from_utf16_lossy(name.unwrap());
                all.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
                more = Process32NextW(shot, &mut entry) != 0;
            }
            CloseHandle(shot);
        }
        let own = std::process::id();
        assert!(all.iter().any(|(id, ..)| *id == own), "of all: {all:?}");
        all
    }

    /// Asks until there is an answer, for ten seconds.
    fn comes<T>(ask: impl Fn() -> Option<T>) -> Option<T> {
        let begun = Instant::now();
        loop {
            let answer = ask();
            if answer.is_some() || begun.elapsed() > Duration::from_secs(10) {
                return answer;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn pings() -> Vec<u32> {
        let is_one = |name: &str| name.to_lowercase().starts_with("ping");
        let all = running().into_iter();
        all.filter(|(.., name)| is_one(name))
            .map(|(id, ..)| id)
            .collect()
    }

    #[test]
    fn what_a_program_that_has_ended_had_started_ends_with_its_job() {
        let start = || {
            let before = pings();
            let mut command = Command::new("cmd");
            command
                .args(["/C", "start", "/B", "ping", "-n", "60", "127.0.0.1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let (mut first, job) = Job::start(&mut command, 0).unwrap();
            assert!(first.wait().unwrap().success());
            let new = || pings().into_iter().find(|id| !before.contains(id));
            (comes(new).expect("it runs on"), job)
        };
        let (ends, job) = start();
        let (stays, dropped) = start();

        job.end().unwrap();
        drop(dropped);
        let is_gone = comes(|| (!pings().contains(&ends)).then_some(()));
        assert!(is_gone.is_some());
        assert!(
            pings().contains(&stays),
            "a job that is only let go of ends nothing"
        );

        let mut end = Command::new("taskkill");
        end.args(["/F", "/PID", &stays.to_string()]);
        assert!(end.start_for_status().unwrap().success());
    }
}
