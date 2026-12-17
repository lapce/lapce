//! End to end: Lapce started with `--automation` on its own profile folder, driven through
//! floem's MCP server. The tests need a display, so they are ignored by default:
//!
//! ```text
//! cargo test -p lapce-app --features automation --test automation -- --ignored
//! ```
#![cfg(feature = "automation")]

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

/// How long a test waits for Lapce to show something.
const PATIENCE: Duration = Duration::from_secs(60);

/// A Lapce process under automation, with a profile folder and a home of its own.
struct Lapce {
    child: Child,
    url: String,
    token: String,
    session: Option<String>,
    http: reqwest::blocking::Client,
    profile: Rc<tempfile::TempDir>,
    home: Rc<tempfile::TempDir>,
}

impl Lapce {
    /// Starts Lapce on `workspace` and connects to its automation server.
    fn open(workspace: &Path) -> Lapce {
        Lapce::open_with_settings(workspace, None)
    }

    /// Starts Lapce on `workspace`, with `settings` as its profile's settings.toml if given.
    fn open_with_settings(workspace: &Path, settings: Option<&str>) -> Lapce {
        let profile = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        if let Some(settings) = settings {
            let config = profile.path().join("config");
            std::fs::create_dir_all(&config).unwrap();
            std::fs::write(config.join("settings.toml"), settings).unwrap();
        }
        Lapce::start(workspace, Rc::new(profile), Rc::new(home))
    }

    /// Starts another Lapce on `workspace` with the same profile folder and home as `other`.
    fn beside(other: &Lapce, workspace: &Path) -> Lapce {
        Lapce::start(workspace, other.profile.clone(), other.home.clone())
    }

    fn start(
        workspace: &Path,
        profile: Rc<tempfile::TempDir>,
        home: Rc<tempfile::TempDir>,
    ) -> Lapce {
        let mut child = lapce_command(profile.path(), home.path())
            .arg("--automation")
            .arg(workspace)
            .stdout(Stdio::piped())
            .spawn()
            .expect("lapce starts");
        let (mut url, mut token) = (None, None);
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        while url.is_none() || token.is_none() {
            line.clear();
            if stdout.read_line(&mut line).unwrap() == 0 {
                let _ = child.kill();
                panic!("lapce exited before printing its automation server");
            }
            let line = line.trim();
            if let Some(v) = line.strip_prefix("LAPCE_AUTOMATION_URL=") {
                url = Some(v.to_string());
            } else if let Some(v) = line.strip_prefix("LAPCE_AUTOMATION_TOKEN=") {
                token = Some(v.to_string());
            }
        }
        let mut lapce = Lapce {
            child,
            url: url.unwrap(),
            token: token.unwrap(),
            session: None,
            http: reqwest::blocking::Client::new(),
            profile,
            home,
        };
        lapce.initialize();
        lapce
    }

    /// Posts one JSON-RPC message and returns the response's message, if it has one.
    fn post(&mut self, message: Value) -> Option<Value> {
        let mut request = self
            .http
            .post(&self.url)
            .bearer_auth(&self.token)
            .header("Accept", "application/json, text/event-stream")
            .json(&message);
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        let response = request.send().expect("the automation server answers");
        assert!(
            response.status().is_success(),
            "{} for {message}",
            response.status()
        );
        if let Some(session) = response.headers().get("Mcp-Session-Id") {
            self.session = Some(session.to_str().unwrap().to_string());
        }
        let body = response.text().unwrap();
        // A streamed response carries each message on a `data:` line.
        let json = body
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(str::trim)
            .find(|data| !data.is_empty())
            .unwrap_or(body.trim());
        (!json.is_empty()).then(|| serde_json::from_str(json).unwrap())
    }

    fn initialize(&mut self) {
        let response = self.post(json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "lapce-automation-test", "version": "0" },
            },
        }));
        assert!(
            response.as_ref().is_some_and(|r| r.get("result").is_some()),
            "{response:?}"
        );
        self.post(
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        );
    }

    /// Calls an MCP tool and returns its text, or the tool's error message as `Err`.
    fn call(&mut self, tool: &str, arguments: Value) -> Result<String, String> {
        let response = self
            .post(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": tool, "arguments": arguments },
            }))
            .expect("a tool call has a response");
        let result = &response["result"];
        let text = result["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if result["isError"].as_bool() == Some(true) || result.is_null() {
            Err(format!("{text}{}", response["error"]))
        } else {
            Ok(text)
        }
    }

    fn press_key(&mut self, key: &str, modifiers: &[&str]) {
        self.call("press_key", json!({ "key": key, "modifiers": modifiers }))
            .unwrap();
    }

    /// Runs a command from the palette by its name.
    fn run_command(&mut self, name: &str) {
        self.type_command(name);
        self.press_key("Enter", &[]);
    }

    /// Quits Lapce from the palette, as a user does, and waits for the process to exit.
    fn quit(&mut self) {
        self.type_command("Quit Editor");
        // Lapce may exit before it replies.
        let _ = self.call("press_key", json!({ "key": "Enter" }));
        let until = Instant::now() + PATIENCE;
        while self.child.try_wait().unwrap().is_none() {
            assert!(
                Instant::now() < until,
                "lapce did not exit after Quit Editor"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Opens the palette and types a command's name. Palette rows carry no names yet, so this
    /// waits for the list to shrink to the typed name's matches.
    fn type_command(&mut self, name: &str) {
        self.press_key("p", &["ctrl", "shift"]);
        let outline =
            self.wait_for("the palette opens", |o| palette_list(o).is_some());
        let (list, before) = palette_list(&outline).unwrap();
        // The palette's input takes key presses; `type_text` does not reach it.
        for c in name.chars() {
            self.press_key(&c.to_string(), &[]);
        }
        self.wait_for(&format!("the palette narrows to {name}"), |o| {
            nodes(o)
                .find(|n| node_id(n) == Some(list))
                .and_then(bounds)
                .is_some_and(|(_, _, _, height)| height < before)
        });
    }

    /// Clicks the left panel's Source Control tab: the third of the unnamed buttons along its
    /// top.
    fn open_source_control(&mut self) {
        let outline = self.snapshot().unwrap();
        let mut tabs = nodes(&outline)
            .filter(|n| n.starts_with("Label value=\"\" #"))
            .filter_map(bounds)
            .filter(|&(_, _, w, h)| w == 25.0 && h == 25.0)
            .collect::<Vec<_>>();
        let top = tabs.iter().map(|t| t.1).fold(f64::INFINITY, f64::min);
        tabs.retain(|t| t.1 == top);
        tabs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (x, y, w, h) = tabs.get(2).copied().unwrap_or_else(|| {
            panic!("no Source Control tab among the left panel's buttons; outline:\n{outline}")
        });
        self.call("click_at", json!({ "x": x + w / 2.0, "y": y + h / 2.0 }))
            .unwrap();
        self.wait_for("the explorer gives way to Source Control", |o| {
            !has_node(o, "Label value=\"File Explorer\"")
        });
    }

    fn snapshot(&mut self) -> Result<String, String> {
        self.call("snapshot", json!({}))
    }

    /// Polls the outline until `done` holds for it, and returns it.
    fn wait_for(&mut self, what: &str, done: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + PATIENCE;
        let mut last = String::new();
        while Instant::now() < deadline {
            match self.snapshot() {
                Ok(outline) if done(&outline) => return outline,
                Ok(outline) => last = outline,
                Err(err) => last = err,
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        panic!("{what} did not happen in {PATIENCE:?}; last outline:\n{last}");
    }
}

impl Drop for Lapce {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The Lapce binary on its own profile folder, with HOME and the XDG folders under `home`.
fn lapce_command(profile: &Path, home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lapce"));
    command
        .arg("--profile-dir")
        .arg(profile)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .stdin(Stdio::null());
    command
}

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The outline's nodes, one per line.
fn nodes(outline: &str) -> impl Iterator<Item = &str> {
    outline.lines().map(str::trim)
}

/// A node's id, from its `#id`.
fn node_id(node: &str) -> Option<u64> {
    node.split(" #").nth(1)?.split(' ').next()?.parse().ok()
}

/// A node's bounds, from its `@x,y widthxheight`.
fn bounds(node: &str) -> Option<(f64, f64, f64, f64)> {
    let mut at = node.split(" @").nth(1)?.split(' ');
    let (x, y) = at.next()?.split_once(',')?;
    let (w, h) = at.next()?.split_once('x')?;
    Some((
        x.parse().ok()?,
        y.parse().ok()?,
        w.parse().ok()?,
        h.parse().ok()?,
    ))
}

/// The palette's result list, the scroll view hanging from the window's top, and its height.
fn palette_list(outline: &str) -> Option<(u64, f64)> {
    nodes(outline)
        .filter(|n| n.starts_with("ScrollView #"))
        .find_map(|n| {
            let (x, y, _, h) = bounds(n)?;
            (x > 100.0 && y < 40.0 && h > 0.0).then_some((node_id(n)?, h))
        })
}

fn has_node(outline: &str, role_and_name: &str) -> bool {
    nodes(outline).any(|node| node.starts_with(role_and_name))
}

/// A git repository on branch `main` with `kept.txt` and `changed.txt` committed, and, if
/// `change`, `changed.txt` edited since.
fn repository(change: bool) -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args([
                "-c",
                "user.name=Lapce Test",
                "-c",
                "user.email=test@example.com",
            ])
            .args(args)
            .current_dir(repo.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", repo.path())
            .stdout(Stdio::null())
            .status()
            .expect("git runs");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.path().join("kept.txt"), "kept\n").unwrap();
    std::fs::write(repo.path().join("changed.txt"), "before\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "Start"]);
    if change {
        std::fs::write(repo.path().join("changed.txt"), "after\n").unwrap();
    }
    repo
}

/// Asserts for a few seconds that no outline matches `wrong`.
fn never(lapce: &mut Lapce, what: &str, wrong: impl Fn(&str) -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let outline = lapce.snapshot().unwrap();
        assert!(!wrong(&outline), "{what}; outline:\n{outline}");
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Every file under `dir`, relative to it.
fn files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path.strip_prefix(dir).unwrap().display().to_string());
            }
        }
    }
    found.sort();
    found
}

#[test]
#[ignore = "needs a display"]
fn the_explorer_status_bar_and_source_control_show_an_uncommitted_change() {
    let repo = repository(true);
    let mut lapce = Lapce::open(repo.path());
    lapce.wait_for("the explorer lists both files", |o| {
        has_node(o, "Label value=\"changed.txt\"")
            && has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.wait_for("the status bar shows main with the change mark", |o| {
        has_node(o, "Label value=\"main*\"")
    });
    lapce.open_source_control();
    lapce.wait_for("Source Control lists changed.txt alone", |o| {
        has_node(o, "Label value=\"changed.txt\"")
            && !has_node(o, "Label value=\"kept.txt\"")
    });
}

#[test]
#[ignore = "needs a display"]
fn a_clean_repository_shows_no_change_mark_and_no_changed_file() {
    let repo = repository(false);
    let mut lapce = Lapce::open(repo.path());
    lapce.wait_for("the explorer lists both files", |o| {
        has_node(o, "Label value=\"changed.txt\"")
            && has_node(o, "Label value=\"kept.txt\"")
    });
    lapce.wait_for("the status bar shows main", |o| {
        has_node(o, "Label value=\"main\"")
    });
    lapce.open_source_control();
    never(&mut lapce, "a change mark or a changed file shows", |o| {
        has_node(o, "Label value=\"main*\"")
            || has_node(o, "Label value=\"changed.txt\"")
            || has_node(o, "Label value=\"kept.txt\"")
    });
}

#[test]
#[ignore = "needs a display"]
fn the_server_listens_on_loopback_needs_its_token_and_keeps_it_out_of_the_log() {
    let repo = repository(false);
    let mut lapce = Lapce::open(repo.path());
    assert!(lapce.url.starts_with("http://127.0.0.1:"), "{}", lapce.url);
    lapce.wait_for("the explorer lists the files", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    let refused = reqwest::blocking::Client::new()
        .post(&lapce.url)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" }))
        .send()
        .unwrap()
        .status();
    assert_eq!(refused, reqwest::StatusCode::UNAUTHORIZED);
    assert!(
        lapce.child.try_wait().unwrap().is_none(),
        "lapce left the foreground"
    );
    let _ = lapce.child.kill();
    let _ = lapce.child.wait();
    let profile = lapce.profile.path();
    let names = files(profile);
    assert!(
        names.iter().any(|name| name.starts_with("data/logs/")),
        "no log in {profile:?}: {names:?}"
    );
    for name in names {
        // The single-instance socket is not a file that can be read.
        let Ok(bytes) = std::fs::read(profile.join(&name)) else {
            continue;
        };
        assert!(
            !String::from_utf8_lossy(&bytes).contains(&lapce.token),
            "the token is in {name}"
        );
    }
}

#[test]
#[ignore = "needs a display"]
fn an_automation_lapce_on_a_profile_in_use_opens_its_own_window_and_server() {
    let repo = repository(false);
    let mut first = Lapce::open(repo.path());
    first.wait_for("the first window", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    let mut second = Lapce::beside(&first, repo.path());
    assert_ne!(first.url, second.url);
    second.wait_for("the second window", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    for lapce in [&mut first, &mut second] {
        let windows: Value =
            serde_json::from_str(&lapce.call("list_windows", json!({})).unwrap())
                .unwrap();
        assert_eq!(windows.as_array().map(Vec::len), Some(1), "{windows}");
    }
}

#[test]
#[ignore = "needs a display"]
fn a_run_writes_only_to_its_profile_folder_and_its_settings_take_effect() {
    let repo = repository(false);
    let mut lapce =
        Lapce::open_with_settings(repo.path(), Some("[core]\nmodal = true\n"));
    lapce.wait_for("modal editing from the profile's settings", |o| {
        has_node(o, "Label value=\"Normal\"")
    });
    lapce.run_command("Disable Modal Editing");
    lapce.wait_for("modal editing off", |o| {
        !has_node(o, "Label value=\"Normal\"")
    });
    let settings = lapce.profile.path().join("config").join("settings.toml");
    let settings = std::fs::read_to_string(settings).unwrap();
    assert!(settings.contains("modal = false"), "{settings}");
    lapce.quit();
    // Mesa, the GL driver, keeps its shader cache in XDG_CACHE_HOME; Lapce writes nothing there.
    let home = files(lapce.home.path())
        .into_iter()
        .filter(|f| !f.starts_with(".cache/mesa_shader_cache"))
        .collect::<Vec<_>>();
    assert_eq!(home, [] as [String; 0], "written to HOME");
    let git = [".git/", "changed.txt", "kept.txt"];
    let workspace = files(repo.path());
    assert!(
        workspace
            .iter()
            .all(|f| git.iter().any(|g| f.starts_with(g))),
        "written to the workspace: {workspace:?}"
    );
}

#[test]
#[ignore = "needs a display"]
fn a_lapce_on_another_profile_opens_its_own_window() {
    let repo = repository(false);
    let mut first = Lapce::open(repo.path());
    first.wait_for("the first window", |o| {
        has_node(o, "Label value=\"kept.txt\"")
    });
    // Without --automation, which implies --new: a Lapce that finds a running instance on its
    // profile's socket hands its paths over and exits.
    let other = tempfile::tempdir().unwrap();
    let mut second = KillOnDrop(
        lapce_command(other.path(), first.home.path())
            .arg("--wait")
            .arg(repo.path())
            .stdout(Stdio::null())
            .spawn()
            .expect("lapce starts"),
    );
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        assert!(
            second.0.try_wait().unwrap().is_none(),
            "the second lapce exited, handing its paths to the first"
        );
        let windows: Value =
            serde_json::from_str(&first.call("list_windows", json!({})).unwrap())
                .unwrap();
        assert_eq!(windows.as_array().map(Vec::len), Some(1), "{windows}");
        std::thread::sleep(Duration::from_millis(250));
    }
}
