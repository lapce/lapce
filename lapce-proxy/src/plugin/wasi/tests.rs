use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::Path,
    process::Command,
    sync::mpsc,
    time::Duration,
};

use lapce_core::process::Start as _;
use lapce_rpc::{
    core::{CoreNotification, CoreRpc, CoreRpcHandler},
    plugin::VoltMetadata,
    proxy::ProxyRpcHandler,
};
use serde_json::{Value, json};

use super::{find_volts, load_volt, start_or_tell, start_volt, unflatten_map};
use crate::plugin::{
    PluginCatalogNotification, PluginCatalogRpc, PluginCatalogRpcHandler,
    psp::PluginServerRpcHandler,
};

#[test]
fn test_unflatten_map() {
    let map: HashMap<String, Value> = serde_json::from_value(json!({
        "a.b.c": "d",
        "a.d": ["e"],
    }))
    .unwrap();
    assert_eq!(
        unflatten_map(&map),
        json!({
            "a": {
                "b": {
                    "c": "d",
                },
                "d": ["e"],
            }
        })
    );
}

#[test]
fn test_load_volt() {
    let lapce_proxy_dir = std::env::current_dir()
        .expect("Can't get \"lapce-proxy\" directory")
        .join("src")
        .join("plugin")
        .join("wasi")
        .join("plugins");

    // Invalid path (file does not exist)
    let path = lapce_proxy_dir.join("some-path");
    match path.canonicalize() {
        Ok(path) => panic!("{path:?} file must not exast, but it is"),
        Err(err) => assert_eq!(err.kind(), std::io::ErrorKind::NotFound),
    };
    // This should return Err since the file does not exist
    if let Ok(volt_metadata) = load_volt(&lapce_proxy_dir) {
        panic!(
            "Unexpected result from `lapce_proxy::plugin::wasi::load_volt` function: {volt_metadata:?}"
        );
    }

    // Invalid file (not readable into a string)
    // Making sure the file exists
    let path = lapce_proxy_dir.join("smiley.png");
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(err) => panic!("{path:?} file must exast, but: {err:?}"),
    };
    // Making sure the data in the file is invalid utf-8
    match std::fs::read_to_string(path.clone()) {
        Ok(str) => panic!(
            "{path:?} file must be invalid utf-8, but it is valid utf-8: {str:?}",
        ),
        Err(err) => assert_eq!(err.kind(), std::io::ErrorKind::InvalidData),
    }
    // This should return Err since the `*.png` file cannot be read as a String
    if let Ok(volt_metadata) = load_volt(&path) {
        panic!(
            "Unexpected result from `lapce_proxy::plugin::wasi::load_volt` function: {volt_metadata:?}",
        );
    }

    // Invalid data in file (cannot be read as VoltMetadata)
    // Making sure the file exists
    let path = lapce_proxy_dir
        .join("some_author.test-plugin-one")
        .join("Light.svg");
    let path = match path.canonicalize() {
        Ok(path) => path,
        Err(err) => panic!("{path:?} file must exast, but: {err:?}"),
    };
    // Making sure the data in the file is valid utf-8 (*.svg file is must be a valid utf-8)
    match std::fs::read_to_string(path.clone()) {
        Ok(_) => {}
        Err(err) => panic!("{path:?} file must be valid utf-8, but {err:?}"),
    }
    // This should return Err since the data in the file cannot be interpreted as VoltMetadata
    if let Ok(volt_metadata) = load_volt(&path) {
        panic!(
            "Unexpected result from `lapce_proxy::plugin::wasi::load_volt` function: {volt_metadata:?}",
        );
    }

    let parent_path = lapce_proxy_dir.join("some_author.test-plugin-one");

    let volt_metadata = match load_volt(&parent_path) {
        Ok(volt_metadata) => volt_metadata,
        Err(error) => panic!("{}", error),
    };

    let wasm_path = parent_path
        .join("lapce.wasm")
        .canonicalize()
        .ok()
        .as_ref()
        .and_then(|path| path.to_str())
        .map(ToOwned::to_owned);

    let color_themes_paths = ["Dark.toml", "Light.toml"]
        .into_iter()
        .filter_map(|theme| {
            parent_path
                .join(theme)
                .canonicalize()
                .ok()
                .as_ref()
                .and_then(|path| path.to_str())
                .map(ToOwned::to_owned)
        })
        .collect::<Vec<_>>();

    let icon_themes_paths = ["Dark.svg", "Light.svg"]
        .into_iter()
        .filter_map(|theme| {
            parent_path
                .join(theme)
                .canonicalize()
                .ok()
                .as_ref()
                .and_then(|path| path.to_str())
                .map(ToOwned::to_owned)
        })
        .collect::<Vec<_>>();

    assert_eq!(
        volt_metadata,
        VoltMetadata {
            name: "some-useful-plugin".to_string(),
            version: "0.1.56".to_string(),
            display_name: "Some Useful Plugin Name".to_string(),
            author: "some_author".to_string(),
            description: "very useful plugin".to_string(),
            icon: Some("icon.svg".to_string()),
            repository: Some("https://github.com/lapce".to_string()),
            wasm: wasm_path,
            color_themes: Some(color_themes_paths),
            icon_themes: Some(icon_themes_paths),
            dir: parent_path.canonicalize().ok(),
            activation: None,
            config: None
        }
    );

    let parent_path = lapce_proxy_dir.join("some_author.test-plugin-two");

    let volt_metadata = match load_volt(&parent_path) {
        Ok(volt_metadata) => volt_metadata,
        Err(error) => panic!("{}", error),
    };

    let wasm_path = parent_path
        .join("lapce.wasm")
        .canonicalize()
        .ok()
        .as_ref()
        .and_then(|path| path.to_str())
        .map(ToOwned::to_owned);

    let color_themes_paths = ["Light.toml"]
        .into_iter()
        .filter_map(|theme| {
            parent_path
                .join(theme)
                .canonicalize()
                .ok()
                .as_ref()
                .and_then(|path| path.to_str())
                .map(ToOwned::to_owned)
        })
        .collect::<Vec<_>>();

    let icon_themes_paths = ["Light.svg"]
        .into_iter()
        .filter_map(|theme| {
            parent_path
                .join(theme)
                .canonicalize()
                .ok()
                .as_ref()
                .and_then(|path| path.to_str())
                .map(ToOwned::to_owned)
        })
        .collect::<Vec<_>>();

    assert_eq!(
        volt_metadata,
        VoltMetadata {
            name: "some-useful-plugin".to_string(),
            version: "0.1.56".to_string(),
            display_name: "Some Useful Plugin Name".to_string(),
            author: "some_author.".to_string(),
            description: "very useful plugin".to_string(),
            icon: Some("icon.svg".to_string()),
            repository: Some("https://github.com/lapce".to_string()),
            wasm: wasm_path,
            color_themes: Some(color_themes_paths),
            icon_themes: Some(icon_themes_paths),
            dir: parent_path.canonicalize().ok(),
            activation: None,
            config: None
        }
    );

    let parent_path = lapce_proxy_dir.join("some_author.test-plugin-three");

    let volt_metadata = match load_volt(&parent_path) {
        Ok(volt_metadata) => volt_metadata,
        Err(error) => panic!("{}", error),
    };

    assert_eq!(
        volt_metadata,
        VoltMetadata {
            name: "some-useful-plugin".to_string(),
            version: "0.1.56".to_string(),
            display_name: "Some Useful Plugin Name".to_string(),
            author: "some_author".to_string(),
            description: "very useful plugin".to_string(),
            icon: Some("icon.svg".to_string()),
            repository: Some("https://github.com/lapce".to_string()),
            // Its file is missing, which the start tells.
            wasm: parent_path
                .canonicalize()
                .unwrap()
                .join("lapce.wasm")
                .to_str()
                .map(ToOwned::to_owned),
            color_themes: Some(Vec::new()),
            icon_themes: Some(Vec::new()),
            dir: parent_path.canonicalize().ok(),
            activation: None,
            config: None
        }
    );
}

#[test]
fn disabled_plugins_find_no_volt_in_the_plugins_folder_or_the_extra_paths() {
    let plugins = std::env::current_dir()
        .unwrap()
        .join("src/plugin/wasi/plugins");
    let extra = [plugins.join("some_author.test-plugin-one")];
    let names = |disabled| -> Vec<String> {
        find_volts(disabled, Some(plugins.clone()), &extra)
            .into_iter()
            .map(|meta| meta.name)
            .collect()
    };
    let enabled = names(false);
    assert!(!enabled.is_empty(), "plugins found when enabled");
    assert_eq!(
        names(true),
        Vec::<String>::new(),
        "plugins found when disabled"
    );
}

/// A volt that answers `initialize`, so that Lapce sends it a second message, and tells of each
/// message once it has read its stdin until nothing is left. Then it does what `end` says.
pub fn volt(end: &str) -> String {
    let answer =
        json!({ "jsonrpc": "2.0", "id": 0, "result": { "capabilities": {} } });
    let told = json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": { "type": 3, "message": "message 0" },
    });
    let (answer, told) = (answer.to_string(), told.to_string());
    let digit = 4096 + told.find("message 0").unwrap() + "message ".len();
    let (answer_len, told_len) = (answer.len(), told.len());
    let quoted = |text: &str| text.replace('"', "\\\"");
    let (answer, told) = (quoted(&answer), quoted(&told));
    format!(
        r#"(module
  (import "wasi_snapshot_preview1" "fd_read"
    (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $proc_exit (param i32)))
  (import "lapce" "host_handle_rpc" (func $host_handle_rpc))
  (memory (export "memory") 2)
  (data (i32.const 2048) "{answer}")
  (data (i32.const 4096) "{told}")
  (global $messages (mut i32) (i32.const 0))
  (func $send (param $text i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $text))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write
      (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
    (call $host_handle_rpc))
  (func $read (result i32)
    (local $all i32)
    (loop $more
      (i32.store (i32.const 0) (i32.const 65536))
      (i32.store (i32.const 4) (i32.const 65536))
      (drop (call $fd_read
        (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
      (local.set $all (i32.add (local.get $all) (i32.load (i32.const 8))))
      (br_if $more (i32.load (i32.const 8))))
    (local.get $all))
  (func (export "handle_rpc")
    (if (i32.eqz (call $read)) (then return))
    (global.set $messages (i32.add (global.get $messages) (i32.const 1)))
    (i32.store8 (i32.const {digit})
      (i32.add (i32.const 48) (global.get $messages)))
    (call $send (i32.const 4096) (i32.const {told_len}))
    (if (i32.eq (global.get $messages) (i32.const 1))
      (then (call $send (i32.const 2048) (i32.const {answer_len}))))
    {end}))"#
    )
}

/// Whether this is the process that runs `test` alone. If not, runs it in one and fails with it:
/// for a test that has folders of its own for all of Lapce, or can end the process.
pub fn is_alone(test: &str) -> bool {
    const ALONE: &str = "LAPCE_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(ALONE, "1")
        .start_for_output()
        .unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let (told, errors) = (text(&output.stdout), text(&output.stderr));
    let status = output.status;
    assert!(status.success(), "{status}\n{told}\n{errors}");
    assert!(told.contains("1 passed"), "no such test: {told}");
    false
}

/// A volt that does `then` at its message number `at`, or at each for 0, with that message at
/// [`READ`] and its length in `$len`. It has `texts` in its memory, and answers `initialize` before
/// all else. `wasi` is the name it knows WASI by.
///
/// It can call `$tell`, for Lapce to show a text, `$write` and `$read_all` on a file, and
/// `$write_file` for a file of its folder.
pub fn volt_that(wasi: &str, at: u32, texts: &[(u32, &str)], then: &str) -> String {
    let quoted = |text: &str| text.replace('"', "\\\"");
    let texts: String = texts
        .iter()
        .map(|(place, text)| {
            format!("  (data (i32.const {place}) \"{}\")\n", quoted(text))
        })
        .collect();
    let answer =
        json!({ "jsonrpc": "2.0", "id": 0, "result": { "capabilities": {} } })
            .to_string();
    let before = r#"{"jsonrpc":"2.0","method":"window/showMessage","params":{"type":3,"message":""#;
    let after = "\"}}";
    format!(
        r#"(module
  (import "{wasi}" "fd_read"
    (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "{wasi}" "fd_write"
    (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "{wasi}" "fd_close" (func $fd_close (param i32) (result i32)))
  (import "{wasi}" "fd_prestat_dir_name"
    (func $fd_prestat_dir_name (param i32 i32 i32) (result i32)))
  (import "{wasi}" "path_open" (func $path_open
    (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "{wasi}" "environ_sizes_get"
    (func $environ_sizes_get (param i32 i32) (result i32)))
  (import "{wasi}" "environ_get"
    (func $environ_get (param i32 i32) (result i32)))
  (import "lapce" "host_handle_rpc" (func $host_handle_rpc))
  (import "lapce" "host_handle_stderr" (func $host_handle_stderr))
  (import "wasi_experimental_http" "req" (func $http_req
    (param i32 i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)))
  (import "wasi_experimental_http" "body_read"
    (func $http_body_read (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 64)
  (data (i32.const 1024) "{before}")
  (data (i32.const 2048) "{after}")
  (data (i32.const 3072) "{answer}")
{texts}
  (global $messages (mut i32) (i32.const 0))
  (global $len (mut i32) (i32.const 0))
  (func $need_none (param $error i32)
    (if (local.get $error) (then unreachable)))
  ;; As Rust's own does, until all is written.
  (func $write (param $file i32) (param $text i32) (param $len i32)
    (loop $more
      (i32.store (i32.const 0) (local.get $text))
      (i32.store (i32.const 4) (local.get $len))
      (call $need_none (call $fd_write
        (local.get $file) (i32.const 0) (i32.const 1) (i32.const 8)))
      (local.set $text (i32.add (local.get $text) (i32.load (i32.const 8))))
      (local.set $len (i32.sub (local.get $len) (i32.load (i32.const 8))))
      (br_if $more (local.get $len))))
  (func $tell (param $text i32) (param $len i32)
    (call $write (i32.const 1) (i32.const 1024) (i32.const {before_len}))
    (call $write (i32.const 1) (local.get $text) (local.get $len))
    (call $write (i32.const 1) (i32.const 2048) (i32.const {after_len}))
    (call $host_handle_rpc))
  (func $read_all (param $file i32) (param $to i32) (result i32)
    (local $all i32)
    (loop $more
      (i32.store (i32.const 0) (i32.add (local.get $to) (local.get $all)))
      (i32.store (i32.const 4) (i32.const 100000))
      (call $need_none (call $fd_read
        (local.get $file) (i32.const 0) (i32.const 1) (i32.const 8)))
      (local.set $all (i32.add (local.get $all) (i32.load (i32.const 8))))
      (br_if $more (i32.load (i32.const 8))))
    (local.get $all))
  ;; Opens a path of the folder, to make it anew or to read it, and gives the error.
  (func $open (param $path i32) (param $len i32) (param $to_write i32)
      (result i32)
    (call $path_open (i32.const 3) (i32.const 0)
      (local.get $path) (local.get $len)
      (if (result i32) (local.get $to_write)
        (then (i32.const 9)) (else (i32.const 0)))
      (if (result i64) (local.get $to_write)
        (then (i64.const 64)) (else (i64.const 2)))
      (i64.const 0) (i32.const 0) (i32.const 12)))
  (func $write_file (param $path i32) (param $path_len i32)
      (param $text i32) (param $len i32)
    (call $need_none (call $open
      (local.get $path) (local.get $path_len) (i32.const 1)))
    (call $write (i32.load (i32.const 12)) (local.get $text) (local.get $len))
    (call $need_none (call $fd_close (i32.load (i32.const 12)))))
  (func (export "handle_rpc")
    (global.set $messages (i32.add (global.get $messages) (i32.const 1)))
    (global.set $len (call $read_all (i32.const 0) (i32.const {READ})))
    (if (i32.eq (global.get $messages) (i32.const 1))
      (then
        (call $write (i32.const 1) (i32.const 3072) (i32.const {answer_len}))
        (call $host_handle_rpc)))
    (if (select (i32.eq (global.get $messages) (i32.const {at}))
        (i32.const 1) (i32.const {at}))
      (then
{then}))))"#,
        before_len = before.len(),
        after_len = after.len(),
        answer_len = answer.len(),
        before = quoted(before),
        after = quoted(after),
        answer = quoted(&answer),
    )
}

const READ: u32 = 1 << 20;

/// A volt that was started from `folder`.
struct Started {
    core_rpc: CoreRpcHandler,
    plugin: PluginServerRpcHandler,
}

impl Started {
    fn new(folder: &Path, wat: &str) -> Self {
        let wasm = folder.join("volt.wat");
        fs::write(&wasm, wat).unwrap();
        let meta = VoltMetadata {
            name: "volt".to_string(),
            version: "0.1.0".to_string(),
            display_name: "Volt".to_string(),
            author: "test".to_string(),
            description: String::new(),
            icon: None,
            repository: None,
            wasm: Some(wasm.to_str().unwrap().to_string()),
            color_themes: None,
            icon_themes: None,
            dir: Some(folder.to_path_buf()),
            activation: None,
            config: None,
        };
        let core_rpc = CoreRpcHandler::new();
        let catalog =
            PluginCatalogRpcHandler::new(core_rpc.clone(), ProxyRpcHandler::new());
        start_volt(None, None, catalog.clone(), meta).unwrap();
        let to_catalog = catalog.plugin_rx.lock().take().unwrap();
        let Ok(PluginCatalogRpc::Handler(
            PluginCatalogNotification::PluginServerLoaded(plugin),
        )) = to_catalog.recv()
        else {
            panic!("the catalog is told of the volt");
        };
        Self { core_rpc, plugin }
    }

    fn told_within(&self, seconds: u64) -> Option<String> {
        let end = std::time::Instant::now() + Duration::from_secs(seconds);
        while let Ok(rpc) = self.core_rpc.rx().recv_deadline(end) {
            if let CoreRpc::Notification(rpc) = rpc
                && let CoreNotification::ShowMessage { message, .. } = *rpc
            {
                return Some(message.message);
            }
        }
        None
    }

    fn told(&self) -> String {
        self.told_within(60).expect("the volt tells of something")
    }
}

const WASI: &str = "wasi_snapshot_preview1";

#[test]
fn a_volt_has_its_folder_as_root_and_nothing_above() {
    let above = tempfile::tempdir().unwrap();
    let folder = above.path().join("volt");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("in.txt"), "in it").unwrap();
    fs::write(above.path().join("above.txt"), "above it").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../above.txt", folder.join("link.txt")).unwrap();
    let texts = [
        (5000, "in.txt"),
        (5100, "../above.txt"),
        (5200, "link.txt"),
        (5300, "out.txt"),
        (5400, "out"),
        (5500, "opened"),
    ];
    let then = r#"
      (call $need_none
        (call $fd_prestat_dir_name (i32.const 3) (i32.const 6000) (i32.const 1)))
      (call $tell (i32.const 6000) (i32.const 1))
      (call $need_none (call $open (i32.const 5000) (i32.const 6) (i32.const 0)))
      (call $tell (i32.const 7000)
        (call $read_all (i32.load (i32.const 12)) (i32.const 7000)))
      (call $write_file (i32.const 5300) (i32.const 7)
        (i32.const 5400) (i32.const 3))
      (if (i32.eqz (call $open (i32.const 5100) (i32.const 12) (i32.const 0)))
        (then (call $tell (i32.const 5500) (i32.const 6))))
      (if (i32.eqz (call $open (i32.const 5200) (i32.const 8) (i32.const 0)))
        (then (call $tell (i32.const 5500) (i32.const 6))))
      (call $tell (i32.const 5400) (i32.const 3))"#;
    let started = Started::new(&folder, &volt_that(WASI, 1, &texts, then));
    assert_eq!(started.told(), "/");
    assert_eq!(started.told(), "in it");
    assert_eq!(started.told(), "out", "nothing above is opened");
    assert_eq!(fs::read_to_string(folder.join("out.txt")).unwrap(), "out");
}

#[test]
fn a_volt_has_the_environment_of_lapce_and_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let texts = [(5000, "env"), (5100, "done")];
    let then = r#"
      (call $need_none
        (call $environ_sizes_get (i32.const 5200) (i32.const 5204)))
      (call $need_none
        (call $environ_get (i32.const 200000) (i32.const 300000)))
      (call $write_file (i32.const 5000) (i32.const 3)
        (i32.const 300000) (i32.load (i32.const 5204)))
      (call $tell (i32.const 5100) (i32.const 4))"#;
    let started = Started::new(folder.path(), &volt_that(WASI, 1, &texts, then));
    assert_eq!(started.told(), "done");
    let env = fs::read_to_string(folder.path().join("env")).unwrap();
    let env: Vec<_> = env.split('\0').collect();
    let has = |name: &str, value: &str| {
        let line = format!("{name}={value}");
        assert!(env.contains(&line.as_str()), "{line} in {env:?}");
    };
    has("VOLT_OS", std::env::consts::OS);
    has("VOLT_ARCH", std::env::consts::ARCH);
    let folder = lsp_types::Url::from_directory_path(folder.path()).unwrap();
    has("VOLT_URI", folder.as_str());
    assert!(env.iter().any(|line| line.starts_with("VOLT_LIBC=")));
    has("CARGO_PKG_NAME", &std::env::var("CARGO_PKG_NAME").unwrap());
}

#[test]
fn a_volt_is_given_and_gives_a_message_of_a_megabyte() {
    let folder = tempfile::tempdir().unwrap();
    let len = 1 << 20;
    let letters: String = (0..len)
        .map(|i: u32| char::from(b'a' + (i.wrapping_mul(2654435761) >> 28) as u8))
        .collect();
    // It gives back the letters, which end before the last two signs and the end of the line.
    let then = format!(
        "(if (i32.gt_u (global.get $len) (i32.const {len}))
          (then (call $tell (i32.sub (i32.add (i32.const {READ}) (global.get $len))
          (i32.const {})) (i32.const {len}))))",
        len + r#""]}"#.len() as u32 + 1
    );
    let started = Started::new(folder.path(), &volt_that(WASI, 0, &[], &then));
    started.plugin.server_notification(
        "test/letters",
        [&letters],
        None,
        None,
        false,
    );
    assert!(
        started.told() == letters,
        "the letters come back as they were"
    );
}

#[test]
fn a_volt_reads_the_answer_to_its_request_in_the_same_call() {
    let folder = tempfile::tempdir().unwrap();
    let request = json!({ "jsonrpc": "2.0", "id": 7, "method": "test/none" });
    let request = request.to_string();
    let texts = [(5000, request.as_str()), (5500, "answer")];
    let then = format!(
        r#"
      (if (call $read_all (i32.const 0) (i32.const {READ})) (then unreachable))
      (call $write (i32.const 1) (i32.const 5000) (i32.const {}))
      (call $host_handle_rpc)
      (global.set $len (call $read_all (i32.const 0) (i32.const {READ})))
      (call $write_file (i32.const 5500) (i32.const 6)
        (i32.const {READ}) (global.get $len))
      (call $tell (i32.const 5500) (i32.const 6))"#,
        request.len()
    );
    let started = Started::new(folder.path(), &volt_that(WASI, 1, &texts, &then));
    assert_eq!(started.told(), "answer");
    let answer = fs::read(folder.path().join("answer")).unwrap();
    let answer: Value = serde_json::from_slice(&answer).unwrap();
    assert_eq!(answer["id"], 7);
    assert!(answer.get("error").is_some(), "{answer}");
}

#[test]
fn a_volt_can_ask_a_server_over_http() {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file", server.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        let (mut request, mut byte) = (Vec::new(), [0]);
        while !request.ends_with(b"\r\n\r\n") {
            client.read_exact(&mut byte).unwrap();
            request.extend(byte);
        }
        let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nback";
        client.write_all(answer).unwrap();
        String::from_utf8(request).unwrap()
    });
    let texts = [(5000, url.as_str()), (5500, "GET"), (5600, "x-volt:1")];
    let then = format!(
        r#"
      (call $need_none (call $http_req
        (i32.const 5000) (i32.const {}) (i32.const 5500) (i32.const 3)
        (i32.const 5600) (i32.const 8) (i32.const 0) (i32.const 0)
        (i32.const 5700) (i32.const 5704)))
      (call $need_none (call $http_body_read (i32.load (i32.const 5704))
        (i32.const 6000) (i32.const 100) (i32.const 5708)))
      (call $tell (i32.const 6000) (i32.load (i32.const 5708)))"#,
        url.len()
    );
    let folder = tempfile::tempdir().unwrap();
    let started = Started::new(folder.path(), &volt_that(WASI, 1, &texts, &then));
    assert_eq!(started.told(), "back");
    let request = served.join().unwrap();
    assert!(request.starts_with("GET /file HTTP/1.1\r\n"), "{request}");
    assert!(request.contains("x-volt: 1\r\n"), "{request}");
}

#[test]
fn a_volt_can_read_into_a_place_of_more_than_128_megabytes() {
    let folder = tempfile::tempdir().unwrap();
    // Nothing is read, as its stdin is empty by then.
    let then = "(drop (memory.grow (i32.const 2400)))
      (i32.store (i32.const 0) (i32.const 4194304))
      (i32.store (i32.const 4) (i32.const 150000000))
      (call $need_none (call $fd_read
        (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
      (call $tell (i32.const 5000) (i32.const 4))";
    let wat = volt_that(WASI, 1, &[(5000, "read")], then);
    assert_eq!(Started::new(folder.path(), &wat).told(), "read");
}

#[test]
fn a_volt_can_know_wasi_by_its_older_name() {
    let folder = tempfile::tempdir().unwrap();
    let texts = [(5000, "out.txt"), (5100, "out")];
    let then = "(call $write_file (i32.const 5000) (i32.const 7)
        (i32.const 5100) (i32.const 3))
      (call $tell (i32.const 5100) (i32.const 3))";
    let wat = volt_that("wasi_unstable", 2, &texts, then);
    let started = Started::new(folder.path(), &wat);
    assert_eq!(started.told(), "out");
    let written = fs::read_to_string(folder.path().join("out.txt")).unwrap();
    assert_eq!(written, "out");
}

#[test]
fn what_a_volt_writes_as_an_error_is_in_the_log() {
    use tracing_log::log;

    struct Heard(mpsc::Sender<(String, String)>);
    impl log::Log for Heard {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            let told = (record.target().to_string(), record.args().to_string());
            let _ = self.0.send(told);
        }
        fn flush(&self) {}
    }
    if !is_alone("plugin::wasi::tests::what_a_volt_writes_as_an_error_is_in_the_log")
    {
        return;
    }
    let (sender, heard) = mpsc::channel();
    log::set_boxed_logger(Box::new(Heard(sender))).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let folder = tempfile::tempdir().unwrap();
    let texts = [(5000, "one"), (5100, "two"), (5200, "told")];
    let then = "(call $write (i32.const 2) (i32.const 5000) (i32.const 3))
      (call $write (i32.const 2) (i32.const 5100) (i32.const 3))
      (call $host_handle_stderr)
      (call $write (i32.const 2) (i32.const 5000) (i32.const 3))
      (call $host_handle_stderr)
      (call $write (i32.const 2) (i32.const 5100) (i32.const 3))
      (call $tell (i32.const 5200) (i32.const 4))";
    let started = Started::new(folder.path(), &volt_that(WASI, 1, &texts, then));
    assert_eq!(started.told(), "told");
    // The last once it is done with the message, though it does not ask for it.
    let next = || heard.recv_timeout(Duration::from_secs(10)).ok();
    let of_volt: Vec<_> = std::iter::from_fn(next)
        .filter(|(target, _)| target == "lapce_proxy::plugin::wasi::test::volt")
        .map(|(_, text)| text)
        .take(3)
        .collect();
    assert_eq!(of_volt, ["onetwo", "one", "two"]);
}

/// Starts a [`volt`] that does `end` after its first message, beside another, in a process of its
/// own, as one that ends Lapce would end the other tests too.
fn ends_alone(test: &str, end: &str, why: &str) {
    if !is_alone(&format!("plugin::wasi::tests::{test}")) {
        return;
    }
    let (one, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let other = Started::new(other.path(), &volt(""));
    assert_eq!(other.told(), "message 1");
    assert_eq!(other.told(), "message 2");
    let one = Started::new(one.path(), &volt(end));
    assert_eq!(one.told(), "message 1");
    let told = one.told();
    let stopped = format!("Volt has stopped: {why}");
    assert!(told.starts_with(&stopped), "{told}");
    assert!(told.ends_with(". Reload Plugin starts it again."), "{told}");
    let send = |started: &Started| {
        let plugin = &started.plugin;
        plugin.server_notification("test/any", Value::Null, None, None, false);
    };
    send(&one);
    assert_eq!(one.told_within(1), None, "it is given nothing more");
    send(&other);
    assert_eq!(other.told(), "message 3");
}

#[test]
fn a_volt_that_exits_ends_alone() {
    let end = "(call $proc_exit (i32.const 1))";
    ends_alone(
        "a_volt_that_exits_ends_alone",
        end,
        "it exited with code 1.",
    );
}

#[test]
fn a_volt_that_exits_without_an_error_ends_alone() {
    let end = "(call $proc_exit (i32.const 0))";
    ends_alone(
        "a_volt_that_exits_without_an_error_ends_alone",
        end,
        "it exited with code 0.",
    );
}

#[test]
fn a_volt_that_panics_ends_alone() {
    ends_alone(
        "a_volt_that_panics_ends_alone",
        "unreachable",
        "wasm trap: ",
    );
}

#[test]
fn a_volt_whose_call_into_lapce_fails_ends_alone() {
    // A place outside the volt's memory, which WASI answers with a trap.
    let end = "(drop (call $fd_write
        (i32.const 1) (i32.const -8) (i32.const 1) (i32.const 8)))";
    ends_alone("a_volt_whose_call_into_lapce_fails_ends_alone", end, "");
}

#[test]
fn a_panic_is_told_by_the_plugins_own_text() {
    let said = "\nthread '<unnamed>' panicked at src/main.rs:5:9:\nno server\n\
                note: run with `RUST_BACKTRACE=1` environment variable";
    let folder = tempfile::tempdir().unwrap();
    let then = format!(
        "(call $write (i32.const 2) (i32.const 5000) (i32.const {})) unreachable",
        said.len()
    );
    let wat = volt_that(WASI, 1, &[(5000, &said.replace('\n', "\\n"))], &then);
    let started = Started::new(folder.path(), &wat);
    assert_eq!(
        started.told(),
        "Volt has stopped: thread '<unnamed>' panicked at src/main.rs:5:9: no server. \
         Reload Plugin starts it again."
    );
}

#[test]
fn only_what_a_plugin_wrote_as_it_ended_is_the_reason() {
    let panic =
        "a line of its own\\nthread '<unnamed>' panicked at src/main.rs:5:9:\\nno";
    let len = panic.replace("\\n", "\n").len();
    let panics =
        format!("(call $write (i32.const 2) (i32.const 5100) (i32.const {len}))");
    let its_text = "thread '<unnamed>' panicked at src/main.rs:5:9: no";
    for (at_end, why) in [(panics.as_str(), its_text), ("", "wasm trap: ")] {
        let folder = tempfile::tempdir().unwrap();
        let then = format!(
            "(if (i32.eq (global.get $messages) (i32.const 2))
              (then {at_end} unreachable))
            (call $write (i32.const 2) (i32.const 5000) (i32.const 6))"
        );
        let texts = [(5000, "asked "), (5100, panic)];
        let wat = volt_that(WASI, 0, &texts, &then);
        let told = Started::new(folder.path(), &wat).told();
        let stopped = format!("Volt has stopped: {why}");
        assert!(told.starts_with(&stopped), "{told}");
        assert!(!told.contains("asked"), "{told}");
    }
}

#[test]
fn a_plugin_without_its_wasm_file_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let about = "name = \"volt\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Volt\"\ndescription = \"\"\nwasm = \"not-built.wasm\"\n";
    fs::write(folder.path().join("volt.toml"), about).unwrap();
    let volt = load_volt(folder.path()).unwrap();
    let core_rpc = CoreRpcHandler::new();
    let catalog =
        PluginCatalogRpcHandler::new(core_rpc.clone(), ProxyRpcHandler::new());
    start_or_tell(None, None, catalog, volt);
    let Ok(CoreRpc::Notification(rpc)) = core_rpc.rx().try_recv() else {
        panic!("nothing is told");
    };
    let CoreNotification::ShowMessage { message, .. } = *rpc else {
        panic!("something else is told");
    };
    assert!(message.message.starts_with("Volt did not start: "));
}

#[test]
fn a_theme_is_not_told_as_one_that_did_not_start() {
    let folder = tempfile::tempdir().unwrap();
    let about = "name = \"theme\"\nversion = \"0.1.0\"\nauthor = \"test\"\n\
                 display-name = \"Theme\"\ndescription = \"\"\n";
    fs::write(folder.path().join("volt.toml"), about).unwrap();
    let theme = load_volt(folder.path()).unwrap();
    let core_rpc = CoreRpcHandler::new();
    let catalog =
        PluginCatalogRpcHandler::new(core_rpc.clone(), ProxyRpcHandler::new());
    start_or_tell(None, None, catalog, theme);
    assert!(core_rpc.rx().try_recv().is_err());
}

#[test]
fn a_reason_is_one_line() {
    let reason = |text: String| super::reason(&anyhow::anyhow!(text).context("why"));
    assert_eq!(reason("one\n   two.\n".to_string()), "one two");
    assert_eq!(reason("\u{e9}".repeat(300)), "\u{e9}".repeat(200) + "...");
}

#[test]
fn a_request_to_a_volt_that_ends_is_answered_with_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let then = "(if (i32.eq (global.get $messages) (i32.const 2))
        (then (call $tell (i32.const 5000) (i32.const 5))))
      (if (i32.eq (global.get $messages) (i32.const 3)) (then unreachable))";
    let wat = volt_that(WASI, 0, &[(5000, "ready")], then);
    let started = Started::new(folder.path(), &wat);
    assert_eq!(started.told(), "ready");
    for when in ["the volt ends at it", "the volt has ended"] {
        let (sender, answers) = std::sync::mpsc::channel();
        started.plugin.server_request_async(
            "test/any",
            Value::Null,
            None,
            None,
            false,
            move |answer| sender.send(answer).unwrap(),
        );
        let answer = answers.recv_timeout(Duration::from_secs(10));
        assert!(matches!(answer, Ok(Err(_))), "{when}: {answer:?}");
    }
}
