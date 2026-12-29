//! Starts the new version when the old one has ended.

use std::{
    ffi::OsStr,
    io::Result,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

use lapce_core::process::Start as _;

use super::place::Place;

/// How long the old one may take to end. After that nothing is started.
const BOUND: Duration = Duration::from_secs(60);

/// Starts what waits for the process `old` to end and then starts the Lapce at `place`, beside any
/// other that runs. For the installer of Windows, `new`, it waits too.
pub fn start_when_gone(
    old: u32,
    place: &Place,
    new: &Path,
    args: &[std::ffi::OsString],
) -> Result<()> {
    let mut all: Vec<&OsStr> = Vec::new();
    let (program, installer) = match place {
        Place::App(app) => {
            let open = ["-n".as_ref(), app.as_os_str(), "--args".as_ref()];
            all.extend(open);
            (Path::new("/usr/bin/open"), None)
        }
        Place::Program(program) | Place::Portable(program) => (&**program, None),
        Place::Installed(program) => (&**program, Some(new)),
    };
    all.push("--new".as_ref());
    all.extend(args.iter().map(|arg| arg.as_os_str()));
    start_program_when_gone(old, BOUND, program, &all, installer.map(|i| (None, i)))
}

/// Starts `program` with `args` once the process `old` has ended, if it does within `bound`, and
/// after an installer if one is given, with the program that runs it in place of `msiexec`.
#[cfg(unix)]
pub fn start_program_when_gone(
    old: u32,
    bound: Duration,
    program: &Path,
    args: &[&OsStr],
    _installer: Option<(Option<&Path>, &Path)>,
) -> Result<()> {
    use std::os::unix::process::CommandExt;

    const WAIT: &str = r#"
old=$1 left=$2
shift 2
while kill -0 "$old" 2>/dev/null; do
    [ "$left" -gt 0 ] || exit 0
    left=$((left - 1))
    sleep 0.1
done
exec "$@"
"#;
    let mut wait = Command::new("/bin/sh");
    wait.args(["-c", WAIT, "sh"])
        .arg(old.to_string())
        .arg((bound.as_millis() / 100).to_string())
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid` is safe between fork and exec. It takes the process out of the terminal,
    // which can close before the old one has ended.
    unsafe {
        wait.pre_exec(|| match libc::setsid() {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    wait.start().map(|_| ())
}

#[cfg(windows)]
pub fn start_program_when_gone(
    old: u32,
    bound: Duration,
    program: &Path,
    args: &[&OsStr],
    installer: Option<(Option<&Path>, &Path)>,
) -> Result<()> {
    use std::os::windows::process::CommandExt;

    use lapce_core::directory::Directory;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    use super::place::without_prefix;

    // Every value comes by the environment, where no character has a meaning to PowerShell. What is
    // started gets none of it. It calls no method: a policy can forbid PowerShell to.
    const WAIT: &str = r#"
$bound = [int]$env:LAPCE_UPDATE_BOUND
$program = $env:LAPCE_UPDATE_PROGRAM
$arguments = $env:LAPCE_UPDATE_ARGS
$msiexec = $env:LAPCE_UPDATE_MSIEXEC
$installer = $env:LAPCE_UPDATE_INSTALLER
$home_folder = $env:LAPCE_UPDATE_HOME
$old = Get-Process -Id $env:LAPCE_UPDATE_OLD -ErrorAction SilentlyContinue
Get-ChildItem env:LAPCE_UPDATE_* | Remove-Item
if ($old) {
    Wait-Process -InputObject $old -Timeout $bound -ErrorAction SilentlyContinue
    if (-not $old.HasExited) { exit }
}
if ($installer) {
    $line = '/i "' + $installer + '" /qb! /norestart'
    Start-Process -FilePath $msiexec -ArgumentList $line -PassThru | Wait-Process
}
if (Test-Path -LiteralPath $program) {
    Start-Process -FilePath $program -ArgumentList $arguments -WorkingDirectory $home_folder
}
"#;
    #[cfg(feature = "test-support")]
    let text = super::testing::as_limited(WAIT);
    #[cfg(not(feature = "test-support"))]
    let text = WAIT;
    let system = system_folder()?;
    // Servers and debuggers without a folder of their own start in Lapce's.
    let home = Directory::home_dir().filter(|home| home.is_dir());
    let line: Vec<_> = args
        .iter()
        .map(|arg| quoted(&arg.to_string_lossy()))
        .collect();
    let mut wait =
        Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    wait.args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(text)
        // PowerShell takes some names of a folder for a pattern, and starts nothing in one.
        .current_dir(&system)
        .env("LAPCE_UPDATE_OLD", old.to_string())
        .env("LAPCE_UPDATE_BOUND", bound.as_secs().to_string())
        .env("LAPCE_UPDATE_PROGRAM", without_prefix(program.into()))
        .env("LAPCE_UPDATE_ARGS", line.join(" "))
        .env("LAPCE_UPDATE_HOME", home.as_ref().unwrap_or(&system));
    if let Some((msiexec, installer)) = installer {
        let msiexec = msiexec
            .map_or_else(|| system.join("msiexec.exe"), |path| path.to_path_buf());
        wait.env("LAPCE_UPDATE_MSIEXEC", without_prefix(msiexec))
            .env("LAPCE_UPDATE_INSTALLER", without_prefix(installer.into()));
    }
    wait.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .start()
        .map(|_| ())
}

/// `arg` in a command line, as a program of Windows takes one apart: backslashes count only before
/// a quote.
#[cfg(any(windows, test))]
fn quoted(arg: &str) -> String {
    let mut quoted = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        if c == '"' {
            quoted.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        quoted.push(c);
    }
    quoted.extend(std::iter::repeat_n('\\', backslashes));
    quoted.push('"');
    quoted
}

#[cfg(windows)]
fn system_folder() -> Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut path = [0; 260];
    // SAFETY: `path` has the length that is given.
    let len = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) }
        as usize;
    match len {
        0 => Err(std::io::Error::last_os_error()),
        len if len > path.len() => Err(std::io::ErrorKind::InvalidFilename.into()),
        len => Ok(std::ffi::OsString::from_wide(&path[..len]).into()),
    }
}

/// Whether another process runs `program`. One of another person can hide which program it is, and
/// counts if that has the same name.
#[cfg(windows)]
pub fn others_run(program: &Path) -> Result<bool> {
    use std::os::windows::ffi::OsStringExt;

    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW,
                Process32NextW, TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    };

    let text = |wide: &[u16]| {
        let len = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
        std::ffi::OsString::from_wide(&wide[..len])
    };
    let is_same = |one: &OsStr, other: &OsStr| {
        one.to_string_lossy().to_lowercase()
            == other.to_string_lossy().to_lowercase()
    };
    let program_of = |pid| {
        // SAFETY: the handle is checked, and closed once; `path` has the length that is given.
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut path = vec![0; 32768];
            let mut len = path.len() as u32;
            let read =
                QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
            CloseHandle(process);
            (read != 0).then(|| text(&path[..len as usize]))
        }
    };
    let name = program.file_name().unwrap_or_default();
    // SAFETY: the handle is checked, and closed once; `entry` says its size.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all, &mut entry) != 0;
        let mut found = false;
        while more && !found {
            let pid = entry.th32ProcessID;
            found = pid != std::process::id()
                && is_same(&text(&entry.szExeFile), name)
                && program_of(pid)
                    .is_none_or(|path| is_same(&path, program.as_os_str()));
            more = Process32NextW(all, &mut entry) != 0;
        }
        CloseHandle(all);
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn an_argument_is_taken_apart_as_it_was() {
        for (arg, line) in [
            ("", r#""""#),
            (r"C:\a folder", r#""C:\a folder""#),
            (r"C:\a folder\", r#""C:\a folder\\""#),
            (r#"a "word""#, r#""a \"word\"""#),
            (r#"a\"b"#, r#""a\\\"b""#),
            ("50% $HOME 文件", "\"50% $HOME 文件\""),
        ] {
            assert_eq!(quoted(arg), line);
        }
    }
}
