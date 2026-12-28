//! A language server whose answers a test scripts, and the test plugin that has Lapce's proxy
//! start it for the workspace's `.txt` files. The server is this test binary, run with
//! [`SERVE`]; it records every message it receives.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::driver::Fixture;

/// The argument that runs this test binary as the scripted language server, followed by the
/// script's path.
pub const SERVE: &str = "--scripted-language-server";

/// What the scripted server answers.
#[derive(Default)]
pub struct Script {
    on_open: Option<Vec<Value>>,
    inline_completion: Vec<(String, bool)>,
    on_change: Option<Vec<Value>>,
    on_signal: Vec<(Option<String>, Vec<Value>)>,
    completion: Vec<(String, String)>,
    first_completion_is_empty: bool,
    marks: Option<String>,
    hover: Option<String>,
    definition: Option<(String, u32)>,
    exit_on: Option<String>,
    starts_on_signal: bool,
    save: Option<Value>,
    registers_saves: bool,
}

impl Script {
    pub fn new() -> Script {
        Script::default()
    }

    /// Publishes `diagnostics` for a file when it opens.
    pub fn on_open(mut self, diagnostics: Vec<Value>) -> Script {
        self.on_open = Some(diagnostics);
        self
    }

    /// Answers one request for an inline completion with `insert`, the first with the first.
    pub fn inline_completion(mut self, insert: &str) -> Script {
        self.inline_completion.push((insert.to_string(), false));
        self
    }

    /// As [`Script::inline_completion`], but answers only once the file has changed again.
    pub fn inline_completion_after_a_change(mut self, insert: &str) -> Script {
        self.inline_completion.push((insert.to_string(), true));
        self
    }

    /// Publishes `diagnostics` for a file when it changes.
    pub fn on_change(mut self, diagnostics: Vec<Value>) -> Script {
        self.on_change = Some(diagnostics);
        self
    }

    /// Publishes `diagnostics` for the last file opened at the next call of
    /// [`Fixture::signal_server`], after the publishes queued before it.
    #[cfg(target_os = "linux")]
    pub fn on_signal(mut self, diagnostics: Vec<Value>) -> Script {
        self.on_signal.push((None, diagnostics));
        self
    }

    /// Publishes `diagnostics` for `file`, relative to the workspace, at the next call of
    /// [`Fixture::signal_server`], after the publishes queued before it.
    pub fn on_signal_for(mut self, file: &str, diagnostics: Vec<Value>) -> Script {
        self.on_signal.push((Some(file.to_string()), diagnostics));
        self
    }

    /// Offers a completion item named `label` that inserts `insert`.
    pub fn completion(mut self, label: &str, insert: &str) -> Script {
        self.completion
            .push((label.to_string(), insert.to_string()));
        self
    }

    /// Answers the first request for completions with none, as a server does that still indexes.
    pub fn first_completion_is_empty(mut self) -> Script {
        self.first_completion_is_empty = true;
        self
    }

    /// Marks the first word of a file in each way there is, named `name`: an error, an inlay
    /// hint, a code lens, a symbol and a semantic colour. It also begins to work on something
    /// that it never ends.
    pub fn marks(mut self, name: &str) -> Script {
        self.marks = Some(name.to_string());
        self.on_open(vec![diagnostic(0, 5, 1, name)])
    }

    /// Answers a hover with `text`, wherever it is.
    pub fn hover(mut self, text: &str) -> Script {
        self.hover = Some(text.to_string());
        self
    }

    /// Has all that is asked about defined at the start of a line of `file`, from 0.
    pub fn definition(mut self, file: &str, line: u32) -> Script {
        self.definition = Some((file.to_string(), line));
        self
    }

    /// Exits at the first call of [`Fixture::signal_server`].
    pub fn exit_on_signal(self) -> Script {
        self.exit_on("signal")
    }

    /// Says what it can do at the first call of [`Fixture::signal_server`].
    pub fn starts_on_signal(mut self) -> Script {
        self.starts_on_signal = true;
        self
    }

    /// Asks to be told of each save, with the text if `with_text`.
    pub fn wants_saves(mut self, with_text: bool) -> Script {
        self.save = Some(json!({ "includeText": with_text }));
        self
    }

    /// Asks to be told of each save once it runs, as rust-analyzer does.
    pub fn registers_saves(mut self) -> Script {
        self.registers_saves = true;
        self
    }

    /// Exits as soon as it receives `method`, answering nothing.
    pub fn exit_on(mut self, method: &str) -> Script {
        self.exit_on = Some(method.to_string());
        self
    }
}

/// A diagnostic over the first `len` characters of `line`. Severity 1 is an error, 2 a warning.
pub fn diagnostic(line: u32, len: u32, severity: u8, message: &str) -> Value {
    json!({
        "range": {
            "start": { "line": line, "character": 0 },
            "end": { "line": line, "character": len },
        },
        "severity": severity,
        "message": message,
    })
}

/// An error at a place between two characters, as a parser reports what it expected there.
pub fn error_at(line: u32, character: u32, message: &str) -> Value {
    let place = json!({ "line": line, "character": character });
    json!({
        "range": { "start": place, "end": place },
        "severity": 1,
        "message": message,
    })
}

const NAME: &str = "scripted-language-server";

fn folder(fixture: &Fixture) -> PathBuf {
    fixture.profile().join(NAME)
}

impl Fixture {
    /// Installs the test plugin and lets Lapce load plugins, still offline, so the scripted
    /// server starts for the workspace's `.txt` files and answers as `script` says.
    pub fn language_server(self, script: Script) -> Fixture {
        self.language_server_named(NAME, script)
    }

    /// The same in a plugin called `name`, beside others. What it receives and its signals are
    /// not those that the functions below are about.
    pub fn language_server_named(self, name: &str, script: Script) -> Fixture {
        let folder = self.profile().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let script_path = folder.join("script.json");
        let completion: Vec<Value> = script
            .completion
            .iter()
            .map(|(label, insert)| json!({ "label": label, "insertText": insert }))
            .collect();
        std::fs::write(
            &script_path,
            json!({
                "record": folder.join("received.jsonl"),
                "on_open": script.on_open,
                "on_change": script.on_change,
                "marks": script.marks,
                "completion": completion,
                "first_completion_is_empty": script.first_completion_is_empty,
                "inline_completion": script.inline_completion,
                "hover": script.hover.map(|text| json!({ "contents": text })),
                "definition": script.definition.map(|(file, line)| {
                    let place = json!({ "line": line, "character": 0 });
                    let file = self.workspace().join(file);
                    json!({
                        "uri": url::Url::from_file_path(file).unwrap(),
                        "range": { "start": place, "end": place },
                    })
                }),
                "exit_on": script.exit_on,
                "starts_on_signal": script.starts_on_signal,
                "save": script.save,
                "registers_saves": script.registers_saves,
                "on_signal": script
                    .on_signal
                    .iter()
                    .map(|(file, diagnostics)| json!({
                        "uri": file.as_ref().map(|file| {
                            url::Url::from_file_path(self.workspace().join(file)).unwrap()
                        }),
                        "diagnostics": diagnostics,
                    }))
                    .collect::<Vec<_>>(),
                "signals": folder,
            })
            .to_string(),
        )
        .unwrap();
        let start = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "host/startLspServer",
            "params": {
                "serverUri": url::Url::from_file_path(std::env::current_exe().unwrap()).unwrap(),
                "serverArgs": [SERVE, script_path],
                "documentSelector": [{ "pattern": "**/*.txt" }],
                "options": null,
            },
        })
        .to_string();
        let volt = format!(
            "name = \"{name}\"\nversion = \"0.1.0\"\n\
             display-name = \"Scripted language server\"\nauthor = \"test\"\n\
             description = \"test\"\nwasm = \"lapce.wasm\"\n\
             [activation]\nworkspace-contains = [\"**/*.txt\"]\n"
        );
        self.with_plugins().plugin(
            &format!("test.{name}"),
            &[
                ("volt.toml", volt.as_bytes()),
                ("lapce.wasm", plugin_text(&start).as_bytes()),
            ],
        )
    }

    /// Has the scripted server make its next `on_signal` publish.
    pub fn signal_server(&self) {
        let folder = folder(self);
        let next = (0..)
            .find(|i| !folder.join(format!("signal-{i}")).exists())
            .unwrap();
        std::fs::write(folder.join(format!("signal-{next}")), "").unwrap();
    }

    /// Makes `record` what the scripted server has written of the messages it received.
    pub fn write_server_record(&self, record: &[u8]) {
        let folder = folder(self);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("received.jsonl"), record).unwrap();
    }

    /// The messages the scripted server received, in order. The server may still be writing the
    /// last one, which is left out until its line is finished.
    pub fn server_received(&self) -> Vec<Value> {
        std::fs::read(folder(self).join("received.jsonl"))
            .unwrap_or_default()
            .split_inclusive(|byte| *byte == b'\n')
            .filter(|line| line.ends_with(b"\n"))
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect()
    }
}

/// A plugin, in WebAssembly text form, that writes `message` to the host once, on the first
/// message the host sends it.
pub fn plugin_text(message: &str) -> String {
    let data: String = message
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("\\{b:02x}")
            }
        })
        .collect();
    format!(
        r#"(module
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "lapce" "host_handle_rpc" (func $host_handle_rpc))
  (memory (export "memory") 1)
  (data (i32.const 16) "{data}")
  (global $sent (mut i32) (i32.const 0))
  (func (export "handle_rpc")
    (if (i32.eqz (global.get $sent))
      (then
        (global.set $sent (i32.const 1))
        (i32.store (i32.const 0) (i32.const 16))
        (i32.store (i32.const 4) (i32.const {len}))
        (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
        (call $host_handle_rpc)))))
"#,
        len = message.len(),
    )
}

/// Runs the scripted server on stdin and stdout until its client exits or its script ends it.
pub fn serve(script: &Path) -> ! {
    let script: Value =
        serde_json::from_str(&std::fs::read_to_string(script).unwrap()).unwrap();
    let mut inline_completions =
        script["inline_completion"].as_array().unwrap().iter();
    let mut held = Vec::new();
    let mut completion_is_empty = script["first_completion_is_empty"] == true;
    let mut record = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(script["record"].as_str().unwrap())
        .unwrap();
    let mut input = BufReader::new(std::io::stdin().lock());
    let opened = std::sync::Arc::new(std::sync::Mutex::new(None::<Value>));
    let publishes = script["on_signal"].as_array().cloned().unwrap_or_default();
    if !publishes.is_empty() {
        let signals = PathBuf::from(script["signals"].as_str().unwrap());
        let opened = opened.clone();
        std::thread::spawn(move || {
            for (i, publish) in publishes.into_iter().enumerate() {
                let signal = signals.join(format!("signal-{i}"));
                loop {
                    let uri = match &publish["uri"] {
                        Value::Null => opened.lock().unwrap().clone(),
                        uri => Some(uri.clone()),
                    };
                    if let (Some(uri), true) = (uri, signal.exists()) {
                        send(json!({
                            "method": "textDocument/publishDiagnostics",
                            "params": { "uri": uri, "diagnostics": publish["diagnostics"] },
                        }));
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        });
    }
    if script["exit_on"].as_str() == Some("signal") {
        let signal = PathBuf::from(script["signals"].as_str().unwrap());
        std::thread::spawn(move || {
            while !signal.join("signal-0").exists() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::process::exit(0);
        });
    }
    while let Some(message) = read_message(&mut input) {
        writeln!(record, "{message}").unwrap();
        let method = message["method"].as_str().unwrap_or_default();
        if script["exit_on"].as_str() == Some(method) {
            std::process::exit(0);
        }
        let uri = &message["params"]["textDocument"]["uri"];
        if method == "textDocument/didOpen" {
            *opened.lock().unwrap() = Some(uri.clone());
        }
        match method {
            "initialize" => {
                let signals = PathBuf::from(script["signals"].as_str().unwrap());
                while script["starts_on_signal"] == true
                    && !signals.join("signal-0").exists()
                {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let sync = match &script["save"] {
                    Value::Null => json!(1),
                    save => json!({ "openClose": true, "change": 1, "save": save }),
                };
                let mut result = json!({
                    "capabilities": {
                        "inlineCompletionProvider": inline_completions.len() > 0,
                        "codeActionProvider": true,
                        "textDocumentSync": sync,
                        "completionProvider": {},
                        "documentFormattingProvider": true,
                        "hoverProvider": true,
                        "definitionProvider": true,
                        "referencesProvider": true,
                        "workspaceSymbolProvider": true,
                    },
                });
                if script["marks"].is_string() {
                    let capabilities = &mut result["capabilities"];
                    capabilities["inlayHintProvider"] = json!(true);
                    capabilities["codeLensProvider"] = json!({});
                    capabilities["documentSymbolProvider"] = json!(true);
                    capabilities["semanticTokensProvider"] = json!({
                        "legend": { "tokenTypes": ["keyword"], "tokenModifiers": [] },
                        "full": true,
                    });
                }
                send(json!({ "id": message["id"], "result": result }));
            }
            "initialized" if script["marks"].is_string() => {
                send(json!({
                    "method": "$/progress",
                    "params": {
                        "token": script["marks"],
                        "value": { "kind": "begin", "title": script["marks"] },
                    },
                }));
            }
            _ if script["marks"].is_string()
                && let Some(result) = mark(method, &script["marks"]) =>
            {
                send(json!({ "id": message["id"], "result": result }));
            }
            "initialized" if script["registers_saves"] == true => {
                send(json!({
                    "id": 1,
                    "method": "client/registerCapability",
                    "params": { "registrations": [{
                        "id": "saves",
                        "method": "textDocument/didSave",
                        "registerOptions": {
                            "includeText": false,
                            "documentSelector": [{ "pattern": "**/*.txt" }],
                        },
                    }] },
                }));
            }
            "textDocument/didOpen" | "textDocument/didChange" => {
                let key = if method == "textDocument/didOpen" {
                    "on_open"
                } else {
                    "on_change"
                };
                if let Some(diagnostics) = script[key].as_array() {
                    send(json!({
                        "method": "textDocument/publishDiagnostics",
                        "params": { "uri": uri, "diagnostics": diagnostics },
                    }));
                }
                held.drain(..).for_each(send);
            }
            "textDocument/inlineCompletion" => {
                let next = inline_completions.next();
                let items = next.map(|next| json!([{ "insertText": next[0] }]));
                let answer = json!({ "id": message["id"], "result": items });
                if next.is_some_and(|next| next[1] == true) {
                    held.push(answer);
                } else {
                    send(answer);
                }
            }
            "textDocument/completion" => {
                let items = match std::mem::take(&mut completion_is_empty) {
                    true => json!([]),
                    false => script["completion"].clone(),
                };
                send(json!({ "id": message["id"], "result": items }))
            }
            "workspace/symbol" => {
                let place = json!({ "line": 2, "character": 0 });
                let symbol = json!({
                    "name": "a_symbol",
                    "kind": 12,
                    "location": {
                        "uri": opened.lock().unwrap().clone(),
                        "range": { "start": place, "end": place },
                    },
                });
                send(json!({ "id": message["id"], "result": [symbol] }))
            }
            "textDocument/hover" => {
                send(json!({ "id": message["id"], "result": script["hover"] }))
            }
            "textDocument/definition" => {
                send(json!({ "id": message["id"], "result": script["definition"] }))
            }
            // Each time a letter more at the start, as a formatter that changes the text does.
            "textDocument/formatting" => {
                let start = json!({ "line": 0, "character": 0 });
                let edit = json!({
                    "range": { "start": start, "end": start },
                    "newText": "f",
                });
                send(json!({ "id": message["id"], "result": [edit] }))
            }
            "exit" => std::process::exit(0),
            _ if message.get("id").is_some() => {
                send(json!({ "id": message["id"], "result": null }))
            }
            _ => {}
        }
    }
    std::process::exit(0)
}

/// The answer to `method` that marks the first five letters with `name`.
fn mark(method: &str, name: &Value) -> Option<Value> {
    let start = json!({ "line": 0, "character": 0 });
    let range = json!({
        "start": start,
        "end": { "line": 0, "character": 5 },
    });
    Some(match method {
        "textDocument/inlayHint" => json!([{ "position": start, "label": name }]),
        "textDocument/codeLens" => json!([{
            "range": range,
            "command": { "title": name, "command": "mark" },
        }]),
        "textDocument/documentSymbol" => json!([{
            "name": name,
            "kind": 13,
            "range": range,
            "selectionRange": range,
        }]),
        "textDocument/semanticTokens/full" => json!({ "data": [0, 0, 5, 0, 0] }),
        _ => return None,
    })
}

fn read_message(input: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            length = value.parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length?];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// Writes `message` to stdout whole, so the signal thread's and the main loop's do not
/// interleave.
fn send(mut message: Value) {
    let mut output = std::io::stdout().lock();
    message["jsonrpc"] = json!("2.0");
    let body = message.to_string();
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    output.flush().unwrap();
}
