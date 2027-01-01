//! What becomes of a text that is typed into a program, by how the program was called.

use std::path::Path;

use lapce_rpc::terminal::ProgramKind;

enum Known {
    Shell,
    /// Another one that carries out what it is given.
    Lines,
    /// Passes on what it is given, or runs a terminal of its own.
    Elsewhere,
    Runs(&'static Runner),
}

/// Runs a program that its arguments name.
#[derive(Default)]
struct Runner {
    names: &'static [&'static str],
    /// The options that have a value, which can be the next argument.
    values: &'static str,
    long_values: &'static [&'static str],
    /// Those whose value is the program itself.
    code: &'static str,
    long_code: &'static [&'static str],
    /// The one that names a module.
    module: Option<char>,
    /// Those that give a prompt, whatever else is run.
    prompt: &'static str,
    long_prompt: &'static [&'static str],
    /// The words in the place of a program that give a prompt.
    prompt_words: &'static [&'static str],
    /// The words before a program.
    run_words: &'static [&'static str],
}

const NONE: Runner = Runner {
    names: &[],
    values: "",
    long_values: &[],
    code: "",
    long_code: &[],
    module: None,
    prompt: "",
    long_prompt: &[],
    prompt_words: &[],
    run_words: &[],
};

static SHELLS: &[&str] = &[
    "ash",
    "bash",
    "busybox",
    "csh",
    "dash",
    "elvish",
    "fish",
    "ksh",
    "mksh",
    "nu",
    "oksh",
    "osh",
    "pdksh",
    "powershell",
    "pwsh",
    "rbash",
    "sh",
    "tcsh",
    "toybox",
    "xonsh",
    "yash",
    "ysh",
    "zsh",
];

static PROMPTS: &[&str] = &[
    "bc",
    "bpython",
    "clickhouse-client",
    "clisp",
    "clj",
    "clojure",
    "cqlsh",
    "dc",
    "duckdb",
    "ftp",
    "gdb",
    "ghci",
    "gnuplot",
    "gore",
    "groovysh",
    "iex",
    "ipdb",
    "ipython",
    "irb",
    "jshell",
    "lldb",
    "mariadb",
    "mongo",
    "mongosh",
    "mycli",
    "mysql",
    "octave",
    "octave-cli",
    "pdb",
    "pgcli",
    "pry",
    "psql",
    "ptpython",
    "redis-cli",
    "rust-gdb",
    "rust-lldb",
    "sbcl",
    "sqlite",
    "sqlite3",
    "sqlplus",
    "utop",
    "valkey-cli",
];

static ELSEWHERE: &[&str] = &[
    "abduco",
    "adb",
    "asciinema",
    "autossh",
    "byobu",
    "chroot",
    "cu",
    "distrobox",
    "doas",
    "docker",
    "docker-compose",
    "dtach",
    "dvtm",
    "et",
    "expect",
    "incus",
    "kubectl",
    "lftp",
    "limactl",
    "lxc",
    "lxc-attach",
    "machinectl",
    "minicom",
    "minikube",
    "mosh",
    "mosh-client",
    "multipass",
    "nc",
    "ncat",
    "nerdctl",
    "netcat",
    "newgrp",
    "nsenter",
    "oc",
    "orb",
    "picocom",
    "pkexec",
    "podman",
    "rlogin",
    "rlwrap",
    "rsh",
    "run0",
    "runuser",
    "screen",
    "script",
    "sftp",
    "slogin",
    "socat",
    "ssh",
    "sshpass",
    "su",
    "sudo",
    "systemd-nspawn",
    "systemd-run",
    "telnet",
    "tio", // spellchecker:disable-line
    "tmate",
    "tmux",
    "toolbox",
    "ttyrec",
    "unbuffer",
    "vagrant",
    "zellij",
];

static RUNNERS: &[Runner] = &[
    Runner {
        names: &["python", "pythonw", "pypy"],
        values: "WXQ",
        long_values: &["--check-hash-based-pycs"],
        code: "c",
        module: Some('m'),
        prompt: "i",
        ..NONE
    },
    Runner {
        names: &["node", "nodejs"],
        values: "rC",
        long_values: &[
            "--require",
            "--import",
            "--loader",
            "--experimental-loader",
            "--conditions",
            "--title",
            "--inspect-port",
        ],
        code: "ep",
        long_code: &["--eval", "--print"],
        prompt: "i",
        long_prompt: &["--interactive"],
        prompt_words: &["inspect"],
        ..NONE
    },
    Runner {
        names: &["bun", "bunx"],
        values: "rcd",
        long_values: &["--preload", "--config", "--cwd", "--env-file", "--define"],
        code: "ep",
        long_code: &["--eval", "--print"],
        prompt_words: &["repl"],
        run_words: &["run", "x"],
        ..NONE
    },
    Runner {
        names: &["deno"],
        values: "crL",
        long_values: &["--config", "--import-map", "--log-level"],
        prompt_words: &["repl"],
        run_words: &["run"],
        ..NONE
    },
    Runner {
        names: &["ruby", "jruby"],
        values: "rIECFKTx",
        code: "e",
        ..NONE
    },
    Runner {
        names: &["perl"],
        values: "IMmFCDix0",
        code: "eE",
        prompt: "d",
        ..NONE
    },
    Runner {
        names: &["php"],
        values: "cdztBRFE",
        code: "rS",
        prompt: "a",
        long_prompt: &["--interactive"],
        ..NONE
    },
    Runner {
        names: &["lua", "luajit", "luau"],
        values: "l",
        code: "e",
        prompt: "i",
        ..NONE
    },
    Runner {
        names: &["julia"],
        values: "JLptCHm",
        long_values: &["--sysimage", "--load", "--procs", "--threads"],
        code: "eE",
        long_code: &["--eval", "--print"],
        prompt: "i",
        ..NONE
    },
    Runner {
        names: &[
            "tclsh", "wish", "swift", "scala", "racket", "guile", "ocaml",
        ],
        values: "lLtI",
        code: "ec",
        prompt: "i",
        prompt_words: &["repl"],
        ..NONE
    },
    Runner {
        names: &["uv", "uvx", "poetry", "pipenv", "pipx", "rye", "hatch"],
        values: "p",
        long_values: &["--python", "--with", "--from", "--directory", "--project"],
        module: Some('m'),
        run_words: &["run", "tool"],
        ..NONE
    },
];

/// The name of a program and what becomes of a text there. `called` is what it was called by, or the
/// title that it gave itself, `file` its program, and `args` are those behind its name.
///
/// One that is not known takes a text: there are new ones every month.
pub fn kind_from_command(
    called: &str,
    file: &Path,
    args: &[String],
) -> (String, ProgramKind) {
    let file = file.file_name().unwrap_or_default().to_string_lossy();
    let name = name(called, &file, args);
    // R has no more to it, but `ghc` and Erlang's machine tell a prompt by an option.
    let has = |option: &str| args.iter().any(|arg| arg == option);
    let is_prompt = match name.as_str() {
        "R" => true,
        "ghc" => has("--interactive"),
        "erl" | "beam.smp" => !has("-noshell") || has("+iex"),
        _ => false,
    };
    if is_prompt {
        return (name, ProgramKind::RunsLines);
    }
    if SHELLS.contains(&plain(&file).as_str()) {
        return (name, ProgramKind::Shell);
    }
    kind(name, args)
}

fn kind(name: String, args: &[String]) -> (String, ProgramKind) {
    match known(&name) {
        None => (name, ProgramKind::TakesText),
        Some(Known::Shell) => (name, ProgramKind::Shell),
        Some(Known::Lines) => (name, ProgramKind::RunsLines),
        Some(Known::Elsewhere) => (name, ProgramKind::LeadsElsewhere),
        Some(Known::Runs(runner)) => match runner.program(args) {
            Program::Prompt => (name, ProgramKind::RunsLines),
            Program::Code => (name, ProgramKind::TakesText),
            Program::Module(module, args) => kind(module, args),
            Program::Script(script, args) => match script_name(script) {
                // What has an ending is called by that at home, as "script.py" is.
                (script, true) => (script, ProgramKind::TakesText),
                (script, false) => kind(script, args),
            },
        },
    }
}

fn known(name: &str) -> Option<Known> {
    let plain = plain(name);
    let without_version = plain.trim_end_matches(|c: char| {
        c.is_ascii_digit() || matches!(c, '.' | '-' | '_')
    });
    [plain.as_str(), without_version]
        .into_iter()
        .find_map(|name| {
            if SHELLS.contains(&name) {
                Some(Known::Shell)
            } else if PROMPTS.contains(&name) {
                Some(Known::Lines)
            } else if ELSEWHERE.contains(&name) {
                Some(Known::Elsewhere)
            } else {
                let runner = RUNNERS.iter().find(|it| it.names.contains(&name));
                runner.map(Known::Runs)
            }
        })
}

fn plain(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn name(called: &str, file: &str, args: &[String]) -> String {
    let base = |path: &str| {
        let base = path.trim_end_matches('/').rsplit('/').next();
        base.unwrap_or_default().to_string()
    };
    let mut called = called;
    // A title can say more behind the name, as "tmux: client (/tmp/tmux-501/default)" does.
    if args.is_empty() && base(called) != file {
        called = called.split(' ').next().unwrap_or(called);
        called = called.trim_end_matches(':');
    }
    // The shell of a login has a "-" before its name.
    let name = base(called.trim_start_matches('-'));
    match name.is_empty() {
        true => file.to_string(),
        false => name,
    }
}

enum Program<'a> {
    /// None, so it takes its lines from the terminal.
    Prompt,
    /// It is among the arguments itself.
    Code,
    Module(String, &'a [String]),
    Script(&'a str, &'a [String]),
}

impl Runner {
    fn program<'a>(&self, args: &'a [String]) -> Program<'a> {
        let mut program = Program::Prompt;
        let mut rest = args;
        while let Some((arg, behind)) = rest.split_first() {
            rest = behind;
            let is_word = |words: &[&str]| words.contains(&arg.as_str());
            if arg == "-" {
                return Program::Prompt;
            } else if arg == "--" {
                if let Some((script, args)) = rest.split_first() {
                    program = Program::Script(script, args);
                }
                break;
            } else if arg.starts_with("--") {
                let long =
                    arg.split_once('=').map_or(arg.as_str(), |(long, _)| long);
                let has_value = long.len() < arg.len();
                if self.long_prompt.contains(&long) {
                    return Program::Prompt;
                } else if self.long_code.contains(&long) {
                    program = Program::Code;
                    if !has_value {
                        rest = rest.get(1..).unwrap_or_default();
                    }
                } else if self.long_values.contains(&long) && !has_value {
                    rest = rest.get(1..).unwrap_or_default();
                }
            } else if let Some(short) = arg.strip_prefix('-') {
                for (at, option) in short.char_indices() {
                    let value = &short[at + option.len_utf8()..];
                    if self.prompt.contains(option) {
                        return Program::Prompt;
                    }
                    let is_module = self.module == Some(option);
                    let is_code = self.code.contains(option);
                    if !is_module && !is_code && !self.values.contains(option) {
                        continue;
                    }
                    // Node's `-pe` has the code in the next one.
                    let more = value.chars().all(|c| self.code.contains(c));
                    if is_code && more && !value.is_empty() {
                        continue;
                    }
                    let mut value = value;
                    if value.is_empty()
                        && let Some((next, behind)) = rest.split_first()
                        && !(is_optional(option) && self.names.contains(&"perl"))
                    {
                        value = next;
                        rest = behind;
                    }
                    if is_module {
                        return Program::Module(value.to_string(), rest);
                    }
                    if is_code {
                        program = Program::Code;
                    }
                    // Python gives what is behind the code to that.
                    if is_code && self.module.is_some() {
                        return program;
                    }
                    break;
                }
            } else if is_word(self.prompt_words) {
                return Program::Prompt;
            } else if !is_word(self.run_words) {
                if !matches!(program, Program::Code) {
                    program = Program::Script(arg, rest);
                }
                break;
            }
        }
        program
    }
}

/// Whether a value of Perl's option is only taken from right behind it.
fn is_optional(option: char) -> bool {
    matches!(option, 'i' | '0' | 'C' | 'D' | 'x')
}

/// What a script is known by: its file, or its package if every package calls it so. And whether the
/// file has an ending.
fn script_name(script: &str) -> (String, bool) {
    const ENDINGS: [&str; 11] = [
        "js", "mjs", "cjs", "ts", "mts", "py", "pyc", "rb", "pl", "php", "lua",
    ];
    const EVERY: [&str; 6] = ["cli", "index", "main", "__main__", "start", "run"];
    const FOLDERS: [&str; 6] = ["bin", "build", "dist", "lib", "src", "out"];
    let mut parts = script.split('/').filter(|part| !matches!(*part, "" | "."));
    let file = parts.next_back().unwrap_or(script);
    let (name, has_ending) = match file.rsplit_once('.') {
        Some((name, ending)) if ENDINGS.contains(&ending) => (name, true),
        _ => (file, false),
    };
    let package = parts.rfind(|part| !FOLDERS.contains(part) && *part != "..");
    let name = match package {
        Some(package) if EVERY.contains(&name) => package,
        _ => name,
    };
    (name.to_string(), has_ending)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lapce_rpc::terminal::ProgramKind::{self, *};

    use super::{ELSEWHERE, PROMPTS, RUNNERS, SHELLS, kind_from_command};

    /// A program that is called by the first word of `line`, with the others behind it.
    fn called(line: &str, file: &str) -> (String, ProgramKind) {
        let mut words = line.split(' ').map(str::to_string);
        let name = words.next().unwrap();
        kind_from_command(&name, Path::new(file), &words.collect::<Vec<_>>())
    }

    #[track_caller]
    fn check(line: &str, name: &str, kind: ProgramKind) {
        let file = line.split(' ').next().unwrap();
        assert_eq!(called(line, file), (name.to_string(), kind), "{line}");
    }

    #[test]
    fn each_known_name_has_its_kind_by_a_path_too() {
        let all = [
            (SHELLS, Shell),
            (PROMPTS, RunsLines),
            (ELSEWHERE, LeadsElsewhere),
        ];
        for (names, kind) in all {
            for name in names {
                check(name, name, kind);
                check(&format!("/usr/local/bin/{name}"), name, kind);
                check(
                    &format!("/opt/my tools/{name}").replace(' ', "_"),
                    name,
                    kind,
                );
                check(&format!("{name} file --option x"), name, kind);
            }
        }
    }

    /// `known` looks for a name in one table after the other.
    #[test]
    fn no_name_is_in_two_tables() {
        let runners = RUNNERS.iter().flat_map(|runner| runner.names);
        let mut names: Vec<_> = [SHELLS, PROMPTS, ELSEWHERE]
            .into_iter()
            .flatten()
            .chain(runners)
            .collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn a_shell_is_one_by_its_name_or_its_file() {
        check("-zsh", "zsh", Shell);
        check("/bin/bash -l", "bash", Shell);
        check("bash-5.2", "bash-5.2", Shell);
        check("ksh93", "ksh93", Shell);
        check("/bin/sh /home/me/claude --resume", "sh", Shell);
        check("bash -c claude", "bash", Shell);
        assert_eq!(called("ash", "/bin/busybox"), ("ash".into(), Shell));
        assert_eq!(called("login", "/bin/zsh"), ("login".into(), Shell));
        assert_eq!(called("", "/bin/zsh"), ("zsh".into(), Shell));
    }

    #[test]
    fn what_is_not_known_takes_a_text() {
        for name in ["claude", "codex", "aider", "vim", "nvim", "less", "x"] {
            check(name, name, TakesText);
            check(&format!("/a/{name} --resume"), name, TakesText);
        }
        let file = "/home/me/.local/share/claude/versions/2.1.358";
        assert_eq!(called("claude", file), ("claude".into(), TakesText));
        assert_eq!(
            called("claude --resume", file),
            ("claude".into(), TakesText)
        );
        assert_eq!(called("", file), ("2.1.358".into(), TakesText));
    }

    #[test]
    fn a_title_counts_as_the_name() {
        let titled =
            |title: &str, file: &str| kind_from_command(title, Path::new(file), &[]);
        for (title, file, name, kind) in [
            ("claude", "/usr/bin/node", "claude", TakesText),
            (
                "claude --resume /home/me",
                "/usr/bin/node",
                "claude",
                TakesText,
            ),
            ("npm exec @openai/codex", "/usr/bin/node", "npm", TakesText),
            (
                "tmux: client (/tmp/tmux-501/default)",
                "/usr/bin/tmux",
                "tmux",
                LeadsElsewhere,
            ),
            // The path of a program that has no arguments.
            ("/a b/codex", "/a b/codex", "codex", TakesText),
            ("/a b/tmux", "/a b/tmux", "tmux", LeadsElsewhere),
        ] {
            assert_eq!(titled(title, file), (name.to_string(), kind), "{title}");
        }
    }

    #[test]
    fn an_interpreter_without_a_script_runs_lines() {
        for line in [
            "python",
            "python3",
            "python3.12",
            "Python",
            "pypy3",
            "python3 -q",
            "python -i",
            "python -i a.py",
            "python -qi a.py",
            "python -im json",
            "python -W ignore",
            "python -Wignore -X dev",
            "python -",
            "node",
            "nodejs",
            "node -i",
            "node --interactive",
            "node -r ./a.js",
            "node --require ./a.js",
            "node --require=./a.js",
            "node inspect a.js",
            "node -e 1 -i",
            "node -",
            "bun repl",
            "deno",
            "deno repl",
            "ruby",
            "ruby -I lib",
            "perl",
            "perl -de 0",
            "perl -d a.pl",
            "php",
            "php -a",
            "lua",
            "lua5.4",
            "lua -i a.lua",
            "lua -e x=1 -i",
            "luajit",
            "julia",
            "julia --project=. -t 4",
            "julia -i a.jl",
            "R",
            "ghc --interactive",
            "erl",
            "guile-3.0",
            "tclsh8.6",
        ] {
            assert_eq!(called(line, "x").1, RunsLines, "{line}");
        }
    }

    #[test]
    fn a_script_or_a_module_counts_in_place_of_its_interpreter() {
        for (line, name, kind) in [
            ("python /usr/bin/ipython", "ipython", RunsLines),
            ("python3 -m IPython", "IPython", RunsLines),
            ("python -m pdb a.py", "pdb", RunsLines),
            ("python -mpdb a.py", "pdb", RunsLines),
            ("ruby /usr/bin/irb", "irb", RunsLines),
            (
                "node /usr/lib/node_modules/@openai/codex/bin/codex",
                "codex",
                TakesText,
            ),
            (
                "node /a/@openai/codex/bin/codex.js -m x",
                "codex",
                TakesText,
            ),
            (
                "node --max-old-space-size=99 /a/codex.js",
                "codex",
                TakesText,
            ),
            (
                "node /a/@anthropic-ai/claude-code/cli.js",
                "claude-code",
                TakesText,
            ),
            (
                "node /a/gemini-cli/dist/index.js -i",
                "gemini-cli",
                TakesText,
            ),
            ("node cli.js", "cli", TakesText),
            ("node -r ./a.js b.js", "b", TakesText),
            ("node -- b.js", "b", TakesText),
            ("python -W ignore /usr/bin/aider", "aider", TakesText),
            ("python -m aider -i", "aider", TakesText),
            ("python a.py -i", "a", TakesText),
            ("python -u /home/me/screen.py", "screen", TakesText),
            ("python script.py", "script", TakesText),
            ("python -m http.server", "http.server", TakesText),
            ("python3 /usr/bin/xonsh", "xonsh", Shell),
            (
                "python /usr/bin/docker-compose up",
                "docker-compose",
                LeadsElsewhere,
            ),
            ("perl -i.bak -n a.pl", "a", TakesText),
            ("bun run agent.ts", "agent", TakesText),
            ("bun x codex", "codex", TakesText),
            ("deno run -A main.ts", "main", TakesText),
            ("uv run python", "python", RunsLines),
            ("uv run --with rich python a.py", "a", TakesText),
            ("python /usr/bin/poetry run python", "python", RunsLines),
        ] {
            check(line, name, kind);
        }
    }

    /// Nobody knows what the code does, as with a program of any other name.
    #[test]
    fn an_interpreter_with_its_code_in_the_arguments_takes_a_text() {
        for line in [
            "python -c input()",
            "python -cinput() -i",
            "python -c input() a -i",
            "node -e 1",
            "node -pe 1",
            "node --eval 1",
            "node --eval=1",
            "ruby -e gets",
            "perl -e 1",
            "perl -lane print",
            "perl -pe s/a/b/",
            "php -r 1",
            "lua -e 1",
            "julia -e 1",
            "erl -noshell",
        ] {
            assert_eq!(called(line, "x").1, TakesText, "{line}");
        }
    }
}
