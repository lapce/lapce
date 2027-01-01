//! The locale of the programs in a terminal. One that is started from the Dock has none in its
//! environment.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::CString,
    sync::LazyLock,
};

use parking_lot::Mutex;

/// The language and the region of the system, or what stands for them in the environment.
static SYSTEM: LazyLock<String> =
    LazyLock::new(|| locale_config::Locale::global_default().to_string());

/// Adds a locale to the environment of a program, where it has none of its own.
pub fn add_to(environment: &mut HashMap<String, String>) {
    let own = |name: &str| {
        let own = environment.get(name).cloned();
        own.or_else(|| std::env::var(name).ok())
    };
    for (name, locale) in variables_for(&SYSTEM, own) {
        environment.entry(name.to_string()).or_insert(locale);
    }
}

/// The variables for a system with the locale `system`, where the environment has `own`.
///
/// A name that macOS has no locale for makes every program fall back to "C", which reads no letter
/// beyond ASCII: in bash such a byte is a key command then. It has none for a language in a region
/// that speaks another, such as `en_SE`, or if the environment has several in one.
fn variables_for(
    system: &str,
    own: impl Fn(&str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    let name = format!("{}.UTF-8", system.replace('-', "_"));
    if exists(&name, libc::LC_ALL_MASK) {
        return vec![("LC_ALL", name)];
    }
    let own = |name| own(name).filter(|locale| !locale.is_empty());
    let mut added = Vec::new();
    let mut names = &["LC_ALL", "LC_CTYPE", "LANG"][..];
    // It wins over all others. A Lapce that wrote one here hands it on to the one it starts.
    if own("LC_ALL").is_some_and(|all| !exists(&all, libc::LC_ALL_MASK)) {
        added.push(("LC_ALL", String::new()));
        names = &names[1..];
    }
    let of_letters = names.iter().find_map(|name| own(name));
    let is_right = of_letters.is_some_and(|locale| {
        locale.ends_with("UTF-8") && exists(&locale, libc::LC_CTYPE_MASK)
    });
    if !is_right {
        added.push(("LC_CTYPE", "UTF-8".to_string()));
    }
    added
}

/// Whether the system has all of the locale `name` that `mask` tells. This changes nothing for
/// this process, as `setlocale` would.
///
/// macOS breaks the heap where two threads are in `newlocale` or `freelocale` at once.
fn exists(name: &str, mask: libc::c_int) -> bool {
    static ANSWERS: Mutex<BTreeMap<(String, libc::c_int), bool>> =
        Mutex::new(BTreeMap::new());

    let mut answers = ANSWERS.lock();
    let is_there = answers
        .entry((name.to_string(), mask))
        .or_insert_with(|| has_locale(name, mask));
    *is_there
}

fn has_locale(name: &str, mask: libc::c_int) -> bool {
    let Ok(name) = CString::new(name) else {
        return false;
    };
    // SAFETY: the name ends with a zero, and a null for the base is allowed. No other thread is in
    // it, by the lock of `exists`.
    let locale =
        unsafe { libc::newlocale(mask, name.as_ptr(), std::ptr::null_mut()) };
    if locale.is_null() {
        return false;
    }
    // SAFETY: it is a locale of our own that nothing uses, and the lock is still held.
    unsafe { libc::freelocale(locale) };
    true
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        process::Command,
        sync::Barrier,
        thread,
        time::{Duration, Instant},
    };

    use alacritty_terminal::event_loop::Msg;
    use lapce_core::process::Start as _;
    use lapce_rpc::{
        core::CoreRpcHandler,
        terminal::{TermId, TerminalProfile},
    };

    use super::{
        super::{Terminal, TerminalSender},
        variables_for,
    };

    #[test]
    fn a_locale_that_the_system_has_not_leaves_the_letters_alone_right() {
        let all = |locale: &str| vec![("LC_ALL", locale.to_string())];
        let letters = vec![("LC_CTYPE", "UTF-8".to_string())];
        let without_all =
            [vec![("LC_ALL", String::new())], letters.clone()].concat();
        let several = "en-US,time=sv-SE";
        for (system, own, expected) in [
            ("en-GB", vec![], all("en_GB.UTF-8")),
            ("zh-CN", vec![], all("zh_CN.UTF-8")),
            (
                "en-GB",
                vec![("LANG", "en_GB.ISO8859-1")],
                all("en_GB.UTF-8"),
            ),
            ("en-SE", vec![], letters.clone()),
            ("en-SE", vec![("LANG", "en_SE.UTF-8")], letters.clone()),
            ("en-SE", vec![("LC_CTYPE", "")], letters.clone()),
            ("zh-Hans-CN", vec![], letters.clone()),
            (
                "en-SE",
                vec![("LC_ALL", "en_SE.UTF-8")],
                without_all.clone(),
            ),
            (several, vec![("LANG", "sv_SE.ISO8859-1")], letters.clone()),
            (several, vec![("LANG", "en_US.UTF-8")], vec![]),
            (
                "en-SE",
                vec![("LC_ALL", "en_SE.UTF-8"), ("LANG", "en_GB.UTF-8")],
                vec![("LC_ALL", String::new())],
            ),
            ("en-SE,ctype=utf-8", vec![("LC_CTYPE", "UTF-8")], vec![]),
            ("", vec![("LC_ALL", "C")], letters),
        ] {
            let of_own = |name: &str| {
                let it = own.iter().find(|(own, _)| *own == name);
                it.map(|(_, locale)| locale.to_string())
            };
            assert_eq!(
                variables_for(system, of_own),
                expected,
                "{system:?} {own:?}"
            );
        }
    }

    /// A crash ends the process, so it is another one. Each window starts its terminals by itself.
    #[test]
    fn terminals_that_start_at_once_can_all_ask_for_a_locale() {
        let test = std::env::current_exe().unwrap();
        for round in 0..40 {
            let output = Command::new(&test)
                .args(["--ignored", "--exact"])
                .arg("terminal::locale::tests::many_ask_at_once")
                .start_for_output()
                .unwrap();
            assert!(output.status.success(), "round {round}: {output:?}");
            let said = String::from_utf8_lossy(&output.stdout);
            assert!(said.contains(" 1 passed"), "none has that name: {said}");
        }
    }

    #[test]
    #[ignore = "run by the other test"]
    fn many_ask_at_once() {
        const AT_ONCE: usize = 16;
        let languages = ["en-GB", "en-US", "de-DE", "fr-FR", "sv-SE", "zh-CN"];
        let start = Barrier::new(AT_ONCE);
        thread::scope(|scope| {
            for _ in 0..AT_ONCE {
                scope.spawn(|| {
                    for system in languages {
                        start.wait();
                        let name = format!("{}.UTF-8", system.replace('-', "_"));
                        assert_eq!(
                            variables_for(system, |_| None),
                            [("LC_ALL", name)]
                        );
                    }
                });
            }
        });
    }

    const FOLDER: &str = "LAPCE_TEST_LOCALE_FOLDER";

    /// What the environment has stands for what the system is set to.
    #[test]
    fn bash_reads_a_letter_beyond_ascii_whatever_the_region() {
        for own in [
            vec![("LANG", "en_GB.UTF-8")],
            vec![("LANG", "en_SE.UTF-8")],
            vec![("LC_ALL", "en_SE.UTF-8")],
            vec![("LANG", "en_SE.UTF-8"), ("LC_CTYPE", "UTF-8")],
            vec![("LANG", "en_US.UTF-8"), ("LC_TIME", "sv_SE.UTF-8")],
        ] {
            let folder = tempfile::tempdir().unwrap();
            let mut test = Command::new(std::env::current_exe().unwrap());
            for (name, _) in std::env::vars().filter(|(name, _)| {
                name == "LANG" || name == "LANGUAGE" || name.starts_with("LC_")
            }) {
                test.env_remove(name);
            }
            let name = "terminal::locale::tests::a_letter_in_a_process_of_its_own";
            let output = test
                .args(["--ignored", "--exact", name])
                .envs(own.clone())
                .env(FOLDER, folder.path())
                .start_for_output()
                .unwrap();
            assert!(output.status.success(), "{own:?}: {output:?}");
            let typed = fs::read(folder.path().join("typed")).unwrap();
            assert_eq!(typed, "éх全".as_bytes(), "{own:?}");
        }
    }

    #[test]
    #[ignore = "run with a locale by the other test"]
    fn a_letter_in_a_process_of_its_own() {
        let folder = PathBuf::from(std::env::var_os(FOLDER).unwrap());
        let profile = TerminalProfile {
            name: "test".to_string(),
            command: Some("/bin/bash".to_string()),
            arguments: Some(vec!["--norc".to_string(), "-i".to_string()]),
            workdir: Some(url::Url::from_file_path(&folder).unwrap()),
            environment: None,
        };
        let mut terminal = Terminal::new(TermId::next(), profile, 80, 24).unwrap();
        let sender =
            TerminalSender::new(terminal.tx.clone(), terminal.poller.clone());
        thread::spawn(move || terminal.run(CoreRpcHandler::new()));
        let types = |text: &str| {
            sender.send(Msg::Input(text.as_bytes().to_vec().into()));
        };
        let wait_for = |name: &str| {
            let bound = Instant::now() + Duration::from_secs(30);
            while !folder.join(name).exists() {
                assert!(Instant::now() < bound, "{name} does not come");
                thread::sleep(Duration::from_millis(5));
            }
        };
        // What is typed before the prompt is read by the terminal itself, not by bash.
        types("PS1= ; touch ready\n");
        wait_for("ready");
        thread::sleep(Duration::from_millis(200));
        types("printf %s éх全 > typed; touch done\n");
        wait_for("done");
        sender.send(Msg::Shutdown);
    }
}
