#[cfg(unix)]
mod in_front;
#[cfg(any(unix, test))]
mod kind;
#[cfg(target_os = "macos")]
mod locale;

use std::{
    borrow::Cow,
    collections::VecDeque,
    io::{self, ErrorKind, Read, Write},
    num::NonZeroUsize,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use alacritty_terminal::{
    event::{OnResize, WindowSize},
    event_loop::Msg,
    tty::{self, EventedPty, EventedReadWrite, Options, Shell, setup_env},
};
use anyhow::{Result, bail};
use crossbeam_channel::{Receiver, Sender};
use directories::BaseDirs;
use lapce_core::panics::or_error;
use lapce_rpc::{
    core::CoreRpcHandler,
    terminal::{InFront, PasteAnswer, TermId, TerminalProfile, TerminalProgram},
};
use polling::PollMode;

const READ_BUFFER_SIZE: usize = 0x10_0000;

#[cfg(any(target_os = "linux", target_os = "macos"))]
const PTY_READ_WRITE_TOKEN: usize = 0;
#[cfg(any(target_os = "linux", target_os = "macos"))]
const PTY_CHILD_EVENT_TOKEN: usize = 1;

#[cfg(target_os = "windows")]
const PTY_READ_WRITE_TOKEN: usize = 2;
#[cfg(target_os = "windows")]
const PTY_CHILD_EVENT_TOKEN: usize = 1;

/// What is asked of a terminal's own thread.
pub enum ToTerminal {
    Msg(Msg),
    InFront(Sender<InFront>),
    Paste(Paste),
}

/// A paste that is for `program` alone.
pub struct Paste {
    program: TerminalProgram,
    text: Vec<u8>,
    answer: Sender<PasteAnswer>,
}

/// An answer that comes from a terminal's thread, or never if the terminal ends before.
pub struct Answer<T> {
    answer: Receiver<T>,
    ended: T,
}

impl<T> Answer<T> {
    pub fn wait(self) -> T {
        self.answer.recv().unwrap_or(self.ended)
    }
}

pub struct TerminalSender {
    tx: Sender<ToTerminal>,
    poller: Arc<polling::Poller>,
}

impl TerminalSender {
    pub fn new(tx: Sender<ToTerminal>, poller: Arc<polling::Poller>) -> Self {
        Self { tx, poller }
    }

    pub fn send(&self, msg: Msg) {
        self.ask(ToTerminal::Msg(msg));
    }

    /// The program that the keys go to.
    pub fn in_front(&self) -> Answer<InFront> {
        let (sender, answer) = crossbeam_channel::bounded(1);
        self.ask(ToTerminal::InFront(sender));
        Answer {
            answer,
            ended: InFront::NotKnown,
        }
    }

    /// Pastes `text`, if `program` is in front as it is written. `ProxyRequest::TerminalPaste` tells
    /// what it holds to.
    pub fn paste(
        &self,
        program: TerminalProgram,
        text: &str,
    ) -> Result<Answer<PasteAnswer>> {
        let is_control =
            |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        if let Some(control) = text.chars().find(|c| is_control(*c)) {
            bail!("A text with {control:?} is not put into a terminal");
        }
        let (sender, answer) = crossbeam_channel::bounded(1);
        self.ask(ToTerminal::Paste(Paste {
            program,
            text: [b"\x1b[200~", text.as_bytes(), b"\x1b[201~"].concat(),
            answer: sender,
        }));
        Ok(Answer {
            answer,
            ended: PasteAnswer::NotWritten(InFront::NotKnown),
        })
    }

    fn ask(&self, ask: ToTerminal) {
        if let Err(err) = self.tx.send(ask) {
            tracing::error!("{:?}", err);
        }
        if let Err(err) = self.poller.notify() {
            tracing::error!("{:?}", err);
        }
    }
}

pub struct Terminal {
    term_id: TermId,
    pub(crate) poller: Arc<polling::Poller>,
    pub(crate) pty: alacritty_terminal::tty::Pty,
    rx: Receiver<ToTerminal>,
    pub tx: Sender<ToTerminal>,
}

/// Opens a terminal, again where macOS says -6 or ENXIO. The first is its EREDRIVEOPEN, "hit by the
/// tty allocation race", by which the kernel tells itself to try again and which it gives away after
/// ten times. Another terminal takes or leaves the same number then. It says ENXIO where all its
/// numbers were taken and one is given back at the same moment, and at the limit of the system too.
fn over_a_race<T>(mut open: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    const ENXIO: i32 = 6;
    let is_race = |error: &io::Error| {
        let error = error.raw_os_error();
        error == Some(-6) || cfg!(target_os = "macos") && error == Some(ENXIO)
    };
    let mut tries = 0;
    loop {
        match open() {
            Err(err) if is_race(&err) && tries < 10 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            opened => return opened,
        }
    }
}

impl Terminal {
    pub fn new(
        term_id: TermId,
        profile: TerminalProfile,
        width: usize,
        height: usize,
    ) -> Result<Terminal> {
        let poll = polling::Poller::new()?.into();

        #[cfg_attr(not(target_os = "macos"), expect(unused_mut))]
        let mut options = Options {
            shell: Terminal::program(&profile),
            working_directory: Terminal::workdir(&profile),
            hold: false,
            env: profile.environment.unwrap_or_default(),
        };

        #[cfg(target_os = "macos")]
        locale::add_to(&mut options.env);

        setup_env();

        let size = WindowSize {
            num_lines: height as u16,
            num_cols: width as u16,
            cell_width: 1,
            cell_height: 1,
        };
        let pty = over_a_race(|| {
            let _starting = lapce_core::process::starting();
            let open = || tty::new(&options, size, 0);
            // On Windows it panics where the program or the folder is not there.
            match cfg!(windows) {
                true => or_error(open).map_err(io::Error::other)?,
                false => open(),
            }
        })?;

        let (tx, rx) = crossbeam_channel::unbounded();

        Ok(Terminal {
            term_id,
            poller: poll,
            pty,
            tx,
            rx,
        })
    }

    pub fn run(&mut self, core_rpc: CoreRpcHandler) {
        let mut state = State::default();
        let mut buf = [0u8; READ_BUFFER_SIZE];

        let poll_opts = PollMode::Level;
        let mut interest = polling::Event::readable(0);

        // Register TTY through EventedRW interface.
        unsafe {
            self.pty
                .register(&self.poller, interest, poll_opts)
                .unwrap();
        }

        let mut events =
            polling::Events::with_capacity(NonZeroUsize::new(1024).unwrap());

        let timeout = Some(Duration::from_secs(6));
        let mut exit_code = None;
        let mut should_exit = false;
        'event_loop: loop {
            events.clear();
            if let Err(err) = self.poller.wait(&mut events, timeout) {
                match err.kind() {
                    ErrorKind::Interrupted => continue,
                    _ => panic!("EventLoop polling error: {err:?}"),
                }
            }

            if should_exit && events.is_empty() {
                break;
            }

            // Handle channel events, if there are any.
            if !self.drain_recv_channel(&mut state) {
                break;
            }

            for event in events.iter() {
                match event.key {
                    PTY_CHILD_EVENT_TOKEN => {
                        if let Some(tty::ChildEvent::Exited(exited_code)) =
                            self.pty.next_child_event()
                        {
                            if let Err(err) = self.pty_read(&core_rpc, &mut buf) {
                                tracing::error!("{:?}", err);
                            }
                            exit_code = exited_code;
                            should_exit = true;
                        }
                    }

                    PTY_READ_WRITE_TOKEN => {
                        if event.is_interrupt() {
                            // Don't try to do I/O on a dead PTY.
                            continue;
                        }

                        if event.readable {
                            match self.pty_read(&core_rpc, &mut buf) {
                                Err(err) => {
                                    // On Linux, a `read` on the master side of a PTY can fail
                                    // with `EIO` if the client side hangs up.  In that case,
                                    // just loop back round for the inevitable `Exited` event.
                                    // This sucks, but checking the process is either racy or
                                    // blocking.
                                    #[cfg(target_os = "linux")]
                                    if err.raw_os_error() == Some(libc::EIO) {
                                        continue;
                                    }

                                    tracing::error!(
                                        "Error reading from PTY in event loop: {}",
                                        err
                                    );
                                    println!("pty read error {err:?}");
                                    break 'event_loop;
                                }
                                Ok(n) => {
                                    if n == 0 && should_exit {
                                        break 'event_loop;
                                    }
                                }
                            }
                        }

                        if event.writable {
                            if let Err(_err) = self.pty_write(&mut state) {
                                // error!(
                                //     "Error writing to PTY in event loop: {}",
                                //     err
                                // );
                                break 'event_loop;
                            }
                        }
                    }
                    _ => (),
                }
            }

            // Register write interest if necessary.
            let needs_write = state.needs_write();
            if needs_write != interest.writable {
                interest.writable = needs_write;

                // Re-register with new interest.
                self.pty
                    .reregister(&self.poller, interest, poll_opts)
                    .unwrap();
            }
        }
        // Who still waits for an answer gets none now.
        self.rx = crossbeam_channel::never();
        core_rpc.terminal_process_stopped(self.term_id, exit_code);
        if let Err(err) = self.pty.deregister(&self.poller) {
            tracing::error!("{:?}", err);
        }
        #[cfg(unix)]
        self.hang_up();
    }

    /// Closes this side of the terminal, and leaves `/dev/null` in its place.
    ///
    /// The drop of `Pty` waits for the shell before it closes its file, and a shell with output
    /// that nobody reads cannot end while that is open. On macOS one letter is enough.
    #[cfg(unix)]
    fn hang_up(&self) {
        use std::os::fd::AsRawFd;

        let closed = std::fs::File::open("/dev/null").and_then(|null| {
            // SAFETY: both are open files, and `Pty` goes on owning its descriptor.
            match unsafe {
                libc::dup2(null.as_raw_fd(), self.pty.file().as_raw_fd())
            } {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        });
        if let Err(err) = closed {
            tracing::error!("{:?}", err);
        }
    }

    /// Drain the channel.
    ///
    /// Returns `false` when a shutdown message was received.
    fn drain_recv_channel(&mut self, state: &mut State) -> bool {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                // `pty_write` takes a write of nothing for a terminal that is full.
                ToTerminal::Msg(Msg::Input(input)) if input.is_empty() => {}
                ToTerminal::Msg(Msg::Input(input)) => {
                    state.write_list.push_back(Writing::new(input));
                }
                ToTerminal::Msg(Msg::Shutdown) => return false,
                ToTerminal::Msg(Msg::Resize(size)) => self.pty.on_resize(size),
                ToTerminal::InFront(answer) => {
                    let _ = answer.send(self.in_front());
                }
                ToTerminal::Paste(paste) => {
                    state.write_list.push_back(Writing::paste(paste));
                }
            }
        }

        true
    }

    fn in_front(&self) -> InFront {
        #[cfg(unix)]
        let program = in_front::program(self.pty.file());
        #[cfg(not(unix))]
        let program = None;
        program.map_or(InFront::NotKnown, InFront::Program)
    }

    #[inline]
    fn pty_read(
        &mut self,
        core_rpc: &CoreRpcHandler,
        buf: &mut [u8],
    ) -> io::Result<usize> {
        let mut total = 0;
        loop {
            match self.pty.reader().read(buf) {
                Ok(0) => {
                    break;
                }
                Ok(n) => {
                    total += n;
                    core_rpc.update_terminal(self.term_id, buf[..n].to_vec());
                }
                Err(err) => match err.kind() {
                    ErrorKind::Interrupted | ErrorKind::WouldBlock => {
                        break;
                    }
                    _ => return Err(err),
                },
            }
        }
        Ok(total)
    }

    #[inline]
    fn pty_write(&mut self, state: &mut State) -> io::Result<()> {
        state.ensure_next();

        'write_many: while let Some(mut current) = state.take_current() {
            // Until its first byte is written, another program can come.
            if current.written == 0
                && let Some((program, answer)) = &current.paste_for
            {
                let in_front = self.in_front();
                if !matches!(&in_front, InFront::Program(it) if it.is_same(program))
                {
                    let _ = answer.send(PasteAnswer::NotWritten(in_front));
                    state.goto_next();
                    continue;
                }
            }
            'write_one: loop {
                match self.pty.writer().write(current.remaining_bytes()) {
                    Ok(0) => {
                        state.set_current(Some(current));
                        break 'write_many;
                    }
                    Ok(n) => {
                        current.advance(n);
                        // The rest follows, whoever is in front then: a paste is not left open.
                        if let Some((_, answer)) = current.paste_for.take() {
                            let _ = answer.send(PasteAnswer::Written);
                        }
                        if current.finished() {
                            state.goto_next();
                            break 'write_one;
                        }
                    }
                    Err(err) => {
                        state.set_current(Some(current));
                        match err.kind() {
                            ErrorKind::Interrupted | ErrorKind::WouldBlock => {
                                break 'write_many;
                            }
                            _ => return Err(err),
                        }
                    }
                }
            }
        }

        Ok(())
    }

    fn workdir(profile: &TerminalProfile) -> Option<PathBuf> {
        if let Some(cwd) = &profile.workdir {
            match cwd.to_file_path() {
                Ok(cwd) => {
                    if cwd.exists() {
                        return Some(cwd);
                    }
                }
                Err(err) => {
                    tracing::error!("{:?}", err);
                }
            }
        }

        BaseDirs::new().map(|d| PathBuf::from(d.home_dir()))
    }

    fn program(profile: &TerminalProfile) -> Option<Shell> {
        if let Some(command) = &profile.command {
            if let Some(arguments) = &profile.arguments {
                Some(Shell::new(command.to_owned(), arguments.to_owned()))
            } else {
                Some(Shell::new(command.to_owned(), Vec::new()))
            }
        } else {
            None
        }
    }
}

struct Writing {
    source: Cow<'static, [u8]>,
    written: usize,
    /// The program that has to be in front for it, and who hears whether it was.
    paste_for: Option<(TerminalProgram, Sender<PasteAnswer>)>,
}

impl Writing {
    #[inline]
    fn new(c: Cow<'static, [u8]>) -> Writing {
        Writing {
            source: c,
            written: 0,
            paste_for: None,
        }
    }

    fn paste(paste: Paste) -> Writing {
        Writing {
            source: paste.text.into(),
            written: 0,
            paste_for: Some((paste.program, paste.answer)),
        }
    }

    #[inline]
    fn advance(&mut self, n: usize) {
        self.written += n;
    }

    #[inline]
    fn remaining_bytes(&self) -> &[u8] {
        &self.source[self.written..]
    }

    #[inline]
    fn finished(&self) -> bool {
        self.written >= self.source.len()
    }
}

#[derive(Default)]
pub struct State {
    write_list: VecDeque<Writing>,
    writing: Option<Writing>,
}

impl State {
    #[inline]
    fn ensure_next(&mut self) {
        if self.writing.is_none() {
            self.goto_next();
        }
    }

    #[inline]
    fn goto_next(&mut self) {
        self.writing = self.write_list.pop_front();
    }

    #[inline]
    fn take_current(&mut self) -> Option<Writing> {
        self.writing.take()
    }

    #[inline]
    fn needs_write(&self) -> bool {
        self.writing.is_some() || !self.write_list.is_empty()
    }

    #[inline]
    fn set_current(&mut self, new: Option<Writing>) {
        self.writing = new;
    }
}

#[cfg(test)]
mod start_tests {
    use lapce_rpc::terminal::{TermId, TerminalProfile};

    use super::Terminal;

    /// alacritty goes on to tell of each program that ends to one that is not there then.
    #[cfg(unix)]
    #[test]
    fn one_that_did_not_start_changes_no_other_error() {
        use std::{io, os::fd::AsRawFd};

        let profile = TerminalProfile {
            name: "test".to_string(),
            command: Some("no-such-program".to_string()),
            arguments: None,
            workdir: None,
            environment: None,
        };
        assert!(Terminal::new(TermId::next(), profile, 50, 10).is_err());
        let (empty, _other) = std::os::unix::net::UnixStream::pair().unwrap();
        empty.set_nonblocking(true).unwrap();
        let mut byte = 0_u8;
        // SAFETY: `byte` has room for the one that is asked for, and the thread is this one.
        let read = unsafe {
            let read = libc::read(empty.as_raw_fd(), (&raw mut byte).cast(), 1);
            libc::pthread_kill(libc::pthread_self(), libc::SIGCHLD);
            read
        };
        let error = io::Error::last_os_error();
        assert_eq!(read, -1);
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
    }

    #[test]
    fn a_program_or_a_folder_that_is_none_is_an_error() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
        let start = |program: &str, workdir| {
            let profile = TerminalProfile {
                name: "test".to_string(),
                command: Some(program.to_string()),
                arguments: None,
                workdir,
                environment: None,
            };
            Terminal::new(TermId::next(), profile, 50, 10)
        };
        assert!(start("no-such-program", None).is_err());
        let file = url::Url::from_file_path(file.path()).unwrap();
        assert!(start(shell, Some(file)).is_err());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        cell::RefCell,
        fs,
        os::fd::FromRawFd,
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    use alacritty_terminal::event_loop::Msg;
    use lapce_rpc::{
        core::{CoreNotification, CoreRpc, CoreRpcHandler},
        terminal::{
            InFront, PasteAnswer, ProgramKind, TermId, TerminalProfile,
            TerminalProgram,
        },
    };

    use super::{Terminal, TerminalSender};

    fn start(dir: &Path, script: &str) -> Terminal {
        let started = dir.join("started");
        let script = script.replace("read line", "touch \"$0\"; read line");
        let profile = TerminalProfile {
            name: "test".to_string(),
            command: Some("/bin/sh".to_string()),
            arguments: Some(vec![
                "-c".to_string(),
                script,
                started.to_str().unwrap().to_string(),
            ]),
            workdir: None,
            environment: None,
        };
        let terminal = Terminal::new(TermId::next(), profile, 50, 10).unwrap();
        wait_until("the shell starts", || fs::exists(&started).unwrap());
        fs::remove_file(&started).unwrap();
        terminal
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let bound = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < bound, "not in time: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The end of a terminal waits for its shell, which can have written what nobody reads.
    #[test]
    fn a_closed_terminal_ends_with_a_shell_that_still_writes() {
        let dir = tempfile::tempdir().unwrap();
        for script in [
            "read line",
            "echo word; read line",
            "trap 'head -c 1000000 /dev/zero; exit' HUP; read line",
            "trap '' HUP; echo word; read line",
        ] {
            let mut terminal = start(dir.path(), script);
            // A shell started later must not hold the first one's terminal open.
            let _later = start(dir.path(), "read line");
            // Closed before anything is read.
            TerminalSender::new(terminal.tx.clone(), terminal.poller.clone())
                .send(Msg::Shutdown);
            let end = thread::spawn(move || terminal.run(CoreRpcHandler::new()));
            wait_until(script, || end.is_finished());
        }
    }

    /// A paste of nothing is one, and what is written after it is still read.
    #[test]
    fn an_empty_text_does_not_hold_up_what_comes_after() {
        let dir = tempfile::tempdir().unwrap();
        let script = "read line; echo $line > \"$0.got\"";
        let mut terminal = start(dir.path(), script);
        let sender =
            TerminalSender::new(terminal.tx.clone(), terminal.poller.clone());
        for text in ["", "wo", "", "rd\n", ""] {
            sender.send(Msg::Input(text.as_bytes().to_vec().into()));
        }
        let got = dir.path().join("started.got");
        let end = thread::spawn(move || terminal.run(CoreRpcHandler::new()));
        wait_until("the shell ends", || end.is_finished());
        assert_eq!(fs::read_to_string(got).unwrap(), "word\n");
    }

    /// What `an_agent_in_a_process_of_its_own` reads before it ends, in bytes.
    const READS: &str = "LAPCE_TEST_AGENT_READS";

    /// What the agent writes last, and what each shell writes when it waits for a line.
    const AGENT_ENDS: &str = "[the agent ends]";
    const PROMPT: &str = "@@ ";

    /// A terminal with an interactive shell in `folder`, where `agent` is a program.
    struct Live {
        folder: tempfile::TempDir,
        sender: TerminalSender,
        runs: Option<thread::JoinHandle<()>>,
        core_rpc: CoreRpcHandler,
        shown: RefCell<Vec<u8>>,
    }

    impl Live {
        fn start(shell: &str) -> Live {
            let folder = tempfile::tempdir().unwrap();
            let own = std::env::current_exe().unwrap();
            std::os::unix::fs::symlink(own, folder.path().join("agent")).unwrap();
            let home = folder.path().to_str().unwrap().to_string();
            // No settings of the person or of the system: they can ask a question, which takes
            // what is typed. `sh` reads the file that `ENV` names, and no other.
            let without_settings = match shell.rsplit_once('/').unwrap().1 {
                "bash" => Some("--norc"),
                "zsh" => Some("-f"),
                _ => None,
            };
            let arguments = without_settings.into_iter().chain(["-i"]);
            let environment = [
                ("HOME", home.as_str()),
                ("HISTFILE", "/dev/null"),
                ("ENV", ""),
                ("PS1", PROMPT),
                (
                    "LC_ALL",
                    if cfg!(target_os = "macos") {
                        "en_US.UTF-8"
                    } else {
                        "C.UTF-8"
                    },
                ),
            ];
            let environment =
                environment.map(|(k, v)| (k.to_string(), v.to_string()));
            let profile = TerminalProfile {
                name: "test".to_string(),
                command: Some(shell.to_string()),
                arguments: Some(arguments.map(str::to_string).collect()),
                workdir: Some(url::Url::from_file_path(&home).unwrap()),
                environment: Some(environment.into()),
            };
            let mut terminal =
                Terminal::new(TermId::next(), profile, 80, 24).unwrap();
            let sender =
                TerminalSender::new(terminal.tx.clone(), terminal.poller.clone());
            let core_rpc = CoreRpcHandler::new();
            let rpc = core_rpc.clone();
            let runs = thread::spawn(move || terminal.run(rpc));
            let live = Live {
                core_rpc,
                folder,
                sender,
                runs: Some(runs),
                shown: RefCell::default(),
            };
            live.run_marker();
            live
        }

        fn types(&self, text: &str) {
            let text = text.as_bytes().to_vec();
            self.sender.send(Msg::Input(text.into()));
        }

        /// The line that starts the agent, which reads so many bytes.
        fn agent(reads: usize) -> String {
            let test = "terminal::tests::an_agent_in_a_process_of_its_own";
            format!("{READS}={reads} ./agent --quiet --ignored --exact {test}")
        }

        /// Starts the agent and waits until it reads.
        fn start_agent(&self, reads: usize) {
            let ready = self.folder.path().join("ready");
            let _ = fs::remove_file(&ready);
            self.types(&format!("{}\n", Live::agent(reads)));
            wait_until("the agent reads", || ready.exists());
        }

        /// What the terminal has shown.
        fn shown(&self) -> String {
            let mut shown = self.shown.borrow_mut();
            for message in self.core_rpc.rx().try_iter() {
                if let CoreRpc::Notification(message) = message
                    && let CoreNotification::UpdateTerminal { content, .. } =
                        *message
                {
                    shown.extend(content);
                }
            }
            String::from_utf8_lossy(&shown).into_owned()
        }

        /// Waits until the shell behind the agent has taken what was left for it.
        fn wait_for_the_shell_to_read(&self) {
            wait_until("the shell waits for a line", || {
                let shown = self.shown();
                let after = shown.rsplit_once(AGENT_ENDS);
                after.is_some_and(|(_, it)| it.contains(PROMPT))
            });
            let mut before = String::new();
            wait_until("the shell shows no more", || {
                let last = std::mem::replace(&mut before, self.shown());
                thread::sleep(Duration::from_millis(100));
                last == before
            });
        }

        /// Has the shell carry a line out.
        fn run_marker(&self) {
            let marker = self.folder.path().join("marker");
            let bound = Instant::now() + Duration::from_secs(30);
            while !marker.exists() {
                assert!(Instant::now() < bound, "the shell runs nothing");
                self.types(": > marker\n");
                let next = Instant::now() + Duration::from_secs(1);
                while !marker.exists() && Instant::now() < next {
                    thread::sleep(Duration::from_millis(2));
                }
            }
            fs::remove_file(marker).unwrap();
        }

        #[track_caller]
        fn wait_for(&self, name: &str, kind: ProgramKind) -> TerminalProgram {
            let mut last = InFront::NotKnown;
            let bound = Instant::now() + Duration::from_secs(20);
            while Instant::now() < bound {
                last = self.sender.in_front().wait();
                if let InFront::Program(program) = &last
                    && program.name == name
                {
                    assert_eq!(program.kind, kind);
                    let own = self.folder.path().canonicalize().unwrap();
                    assert_eq!(program.folder.as_ref(), Some(&own));
                    return program.clone();
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("{name} does not come, but {last:?}");
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            if thread::panicking() {
                let shown = self.shown();
                let start = shown.len().saturating_sub(2000);
                let last = &shown[shown.ceil_char_boundary(start)..];
                eprintln!("the terminal: {last:?}");
            }
            self.sender.send(Msg::Shutdown);
            if let Some(runs) = self.runs.take() {
                let _ = runs.join();
            }
        }
    }

    /// The path and the name of each shell that the tests need. All are there in CI.
    fn shells() -> Vec<(String, &'static str)> {
        let found = |name| {
            let mut folders = ["/bin", "/usr/bin"].iter();
            let path = folders.find_map(|folder| {
                let path = format!("{folder}/{name}");
                Path::new(&path).exists().then_some(path)
            });
            if path.is_none() {
                assert!(std::env::var_os("CI").is_none(), "{name} is not there");
                eprintln!("{name} is not there, so it is not tried");
            }
            Some((path?, name))
        };
        ["bash", "zsh", "sh"]
            .into_iter()
            .filter_map(found)
            .collect()
    }

    /// Reads a number of bytes one by one, as they come, and ends.
    #[test]
    #[ignore = "run in a terminal by the other tests"]
    fn an_agent_in_a_process_of_its_own() {
        use std::io::{Read, Write};

        let reads: usize = std::env::var(READS).unwrap().parse().unwrap();
        // macOS's bash can start it before it gives it the terminal. To set the modes would stop
        // it then, and nobody would take it up again.
        // SAFETY: nothing of this process handles the signal, and 0 is the terminal.
        unsafe { libc::signal(libc::SIGTTOU, libc::SIG_IGN) };
        wait_until("the agent has the terminal", || unsafe {
            libc::tcgetpgrp(0) == libc::getpgrp()
        });
        // SAFETY: `modes` is filled before it is read, and 0 is the terminal.
        let before = unsafe {
            let mut modes = std::mem::zeroed::<libc::termios>();
            assert_eq!(libc::tcgetattr(0, &mut modes), 0);
            let before = modes;
            modes.c_lflag &= !(libc::ICANON | libc::ECHO);
            assert_eq!(libc::tcsetattr(0, libc::TCSANOW, &modes), 0);
            before
        };
        fs::write("ready", "").unwrap();
        // SAFETY: 0 is open, and it stays so.
        let mut terminal = std::mem::ManuallyDrop::new(unsafe {
            <fs::File as FromRawFd>::from_raw_fd(0)
        });
        let mut read = Vec::new();
        for _ in 0..reads {
            let mut byte = [0];
            terminal.read_exact(&mut byte).unwrap();
            read.push(byte[0]);
        }
        fs::write("read", read).unwrap();
        writeln!(terminal, "{AGENT_ENDS}").unwrap();
        // SAFETY: these are the modes from before.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &before) };
    }

    #[test]
    fn the_program_in_front_is_told_as_it_changes() {
        for (path, shell) in shells() {
            let live = Live::start(&path);
            let first = live.wait_for(shell, ProgramKind::Shell);

            live.start_agent(3);
            let agent = live.wait_for("agent", ProgramKind::TakesText);
            assert!(!agent.is_same(&first));
            live.types("\x1a");
            let stopped = live.wait_for(shell, ProgramKind::Shell);
            assert!(stopped.is_same(&first), "{shell}: with the agent stopped");
            live.types("fg\n");
            let again = live.wait_for("agent", ProgramKind::TakesText);
            assert!(again.is_same(&agent), "{shell}: taken up again");
            // A shell can have put its own modes back, where a line has to end.
            live.types("abc\n");
            let ended = live.wait_for(shell, ProgramKind::Shell);
            assert!(ended.is_same(&first), "{shell}: after the end");

            live.start_agent(3);
            let next = live.wait_for("agent", ProgramKind::TakesText);
            assert!(!next.is_same(&agent), "{shell}: another one of that name");
        }
    }

    #[test]
    fn the_first_of_two_in_a_pipe_is_in_front_until_it_ends() {
        for (path, shell) in shells() {
            let live = Live::start(&path);
            live.types(&format!("{} | cat\n", Live::agent(3)));
            live.wait_for("agent", ProgramKind::TakesText);
            live.types("abc");
            live.wait_for(shell, ProgramKind::Shell);

            live.types("true | sleep 100\n");
            wait_until("the first ends", || {
                live.sender.in_front().wait() == InFront::NotKnown
            });
        }
    }

    #[test]
    fn a_script_is_in_front_of_the_program_it_starts_unless_it_becomes_that() {
        for (path, shell) in shells() {
            let live = Live::start(&path);
            for (exec, name, kind) in [
                ("", shell, ProgramKind::Shell),
                ("exec env ", "agent", ProgramKind::TakesText),
            ] {
                let first = live.wait_for(shell, ProgramKind::Shell);
                let script = format!("{exec}{}\ntrue\n", Live::agent(3));
                fs::write(live.folder.path().join("script"), script).unwrap();
                let ready = live.folder.path().join("ready");
                let _ = fs::remove_file(&ready);
                live.types(&format!("{path} ./script\n"));
                wait_until("the agent reads", || ready.exists());
                let script = live.wait_for(name, kind);
                assert!(!script.is_same(&first));
                live.types("abc");
                wait_until("the script ends", || {
                    matches!(live.sender.in_front().wait(),
                        InFront::Program(it) if it.is_same(&first))
                });
            }
        }
    }

    #[test]
    fn a_program_that_names_itself_has_that_name() {
        for (path, _) in shells() {
            let live = Live::start(&path);
            live.types("perl -e '$0 = \"claude\"; sleep 100' and more\n");
            live.wait_for("claude", ProgramKind::TakesText);
        }
    }

    #[test]
    fn a_paste_comes_to_its_program_in_one_with_both_marks() {
        let text = "one 文件 'two' $(three) \u{200b}";
        let pasted = format!("\x1b[200~{text}\x1b[201~");
        let live = Live::start("/bin/sh");
        live.start_agent(pasted.len());
        let agent = live.wait_for("agent", ProgramKind::TakesText);
        let answer = live.sender.paste(agent, text).unwrap().wait();
        assert_eq!(answer, PasteAnswer::Written);
        live.wait_for("sh", ProgramKind::Shell);
        let read = fs::read(live.folder.path().join("read")).unwrap();
        assert_eq!(read, pasted.as_bytes());
    }

    #[test]
    fn nothing_is_pasted_once_another_program_is_in_front() {
        for (path, shell) in shells() {
            let live = Live::start(&path);
            let first = live.wait_for(shell, ProgramKind::Shell);
            live.start_agent(1);
            let agent = live.wait_for("agent", ProgramKind::TakesText);
            // Before the paste, in the same queue.
            live.types("a");
            wait_until("the agent ends", || {
                matches!(live.sender.in_front().wait(),
                    InFront::Program(it) if it.is_same(&first))
            });
            match live.sender.paste(agent, "no such program").unwrap().wait() {
                PasteAnswer::NotWritten(InFront::Program(program)) => {
                    assert!(program.is_same(&first));
                }
                answer => panic!("{shell}: {answer:?}"),
            }
            // What is typed is a command by itself, so nothing is before it.
            live.types(": > fine\n");
            let fine = live.folder.path().join("fine");
            wait_until("the line is carried out", || fine.exists());
        }
    }

    /// A shell in the process of the agent is another program.
    #[test]
    fn nothing_is_pasted_into_what_the_program_has_become() {
        let live = Live::start("/bin/sh");
        live.types("sh -c 'sleep 1; exec sleep 100'\n");
        let script = live.wait_for("sh", ProgramKind::Shell);
        let sleep = live.wait_for("sleep", ProgramKind::TakesText);
        // The interactive one can have been seen first.
        if script.process == sleep.process {
            assert_eq!(script.started, sleep.started);
        }
        let as_before = TerminalProgram {
            process: sleep.process,
            started: sleep.started,
            ..script
        };
        let answer = live.sender.paste(as_before, "a").unwrap().wait();
        assert_eq!(answer, PasteAnswer::NotWritten(InFront::Program(sleep)));
    }

    #[test]
    fn a_paste_into_a_terminal_that_has_ended_is_not_written() {
        let live = Live::start("/bin/sh");
        let shell = live.wait_for("sh", ProgramKind::Shell);
        live.types("exit\n");
        wait_until("the shell ends", || {
            live.runs.as_ref().unwrap().is_finished()
        });
        assert_eq!(live.sender.in_front().wait(), InFront::NotKnown);
        let answer = live.sender.paste(shell, "a").unwrap().wait();
        assert_eq!(answer, PasteAnswer::NotWritten(InFront::NotKnown));
    }

    #[test]
    fn a_text_with_a_control_character_is_refused_whole() {
        let live = Live::start("/bin/sh");
        live.start_agent(1);
        let agent = live.wait_for("agent", ProgramKind::TakesText);
        let controls = (0..0x20).chain(0x7f..0xa0).chain([0x2028, 0x2029]);
        for control in controls.filter_map(char::from_u32) {
            for text in [
                format!("a{control}b"),
                format!("{control}"),
                format!("a{control}"),
            ] {
                let answer = live.sender.paste(agent.clone(), &text);
                assert!(answer.is_err(), "{text:?}");
            }
        }
        // The agent would have ended with the first byte.
        let still = live.wait_for("agent", ProgramKind::TakesText);
        assert!(still.is_same(&agent));
    }

    #[test]
    fn a_terminal_that_lost_a_race_in_the_kernel_is_opened_again() {
        let tries_of = |errors: &[i32]| {
            let mut errors = errors.iter();
            let mut tries = 0;
            let opened = super::over_a_race(|| {
                tries += 1;
                let error = errors
                    .next()
                    .map(|of| std::io::Error::from_raw_os_error(*of));
                error.map_or(Ok(()), Err)
            });
            (opened.map_err(|err| err.raw_os_error()), tries)
        };
        assert_eq!(tries_of(&[]), (Ok(()), 1));
        assert_eq!(tries_of(&[-6, -6, -6]), (Ok(()), 4));
        assert_eq!(tries_of(&[-6, 5]), (Err(Some(5)), 2));
        assert_eq!(tries_of(&[-6; 100]).0, Err(Some(-6)));
        let is_macos = cfg!(target_os = "macos");
        let expected = if is_macos {
            (Ok(()), 3)
        } else {
            (Err(Some(6)), 1)
        };
        assert_eq!(tries_of(&[6, 6]), expected);
        assert_eq!(tries_of(&[6; 100]).0, Err(Some(6)));
    }

    /// The program can end with a part of the paste read, and the shell has the rest at its prompt.
    #[test]
    fn a_shell_that_gets_the_rest_of_a_paste_carries_nothing_out() {
        // A letter on each side of the backticks, as the program can have read a part of one.
        const TEXT: &str =
            "\u{5168};touch ran;`touch ran` \u{445};touch ran&touch ran||touch ran";
        // With no R before them, these two run the last line of the history.
        const TEXT_IN_VI: &str =
            "R kvZZ k0xPP0r#1# \u{5168};`touch ran` \u{445};touch ran&touch ran";
        // As Lapce sends the comments of a review, with commands in all that is not its own.
        const COMMENTS: &str = include_str!("terminal/testdata/comments.txt");
        let rounds = std::env::var("LAPCE_TEST_ROUNDS");
        let rounds: usize = rounds.map_or(1, |rounds| rounds.parse().unwrap());
        let ends = Arc::new(AtomicBool::new(false));
        let cores = thread::available_parallelism().map_or(4, |cores| cores.get());
        // It would slow the tests beside it down.
        let busy = if rounds > 1 { cores } else { 0 };
        let load: Vec<_> = (0..busy)
            .map(|_| {
                let ends = ends.clone();
                thread::spawn(move || {
                    while !ends.load(Ordering::Relaxed) {
                        std::hint::spin_loop();
                    }
                })
            })
            .collect();
        let step = if rounds > 1 { 1 } else { 17 };
        let modes = [
            ("set -o emacs", TEXT, 1),
            ("set -o vi", TEXT_IN_VI, 1),
            ("set -o emacs", COMMENTS, step),
            ("set -o vi", COMMENTS, step),
        ];
        const AT_A_TIME: usize = 4;
        let tried: Vec<_> = shells()
            .into_iter()
            .flat_map(|(path, shell)| modes.map(|mode| (path.clone(), shell, mode)))
            .flat_map(|it| (0..AT_A_TIME).map(move |first| (it.clone(), first)))
            .map(|((path, shell, (mode, text, step)), first)| {
                thread::spawn(move || {
                    let whole = text.len() + "\x1b[200~\x1b[201~".len();
                    let all = (0..rounds).flat_map(|_| (0..=whole).step_by(step));
                    for reads in all.skip(first).step_by(AT_A_TIME) {
                        // Ctrl-C does not always clear the prompt of a bash, so each has its own.
                        let live = Live::start(&path);
                        live.types(&format!("{mode}\n"));
                        live.start_agent(reads.max(1));
                        // The line of the agent is the last of the history, and makes it again.
                        let ready = live.folder.path().join("ready");
                        fs::remove_file(&ready).unwrap();
                        let agent = live.wait_for("agent", ProgramKind::TakesText);
                        if reads == 0 {
                            // It ends before the first of it.
                            live.types("a");
                        }
                        let answer = live.sender.paste(agent, text).unwrap().wait();
                        if reads > 0 {
                            assert_eq!(answer, PasteAnswer::Written);
                        }
                        live.wait_for_the_shell_to_read();
                        let ran = live.folder.path().join("ran").exists();
                        assert!(!ran, "{shell}, {mode}: {reads} were read");
                        let again = ready.exists();
                        assert!(!again, "{shell}, {mode}: {reads} were read");
                    }
                })
            })
            .collect();
        let tried: Vec<_> = tried.into_iter().map(|it| it.join()).collect();
        ends.store(true, Ordering::Relaxed);
        for load in load {
            load.join().unwrap();
        }
        for tried in tried {
            tried.unwrap();
        }
    }
}
