use std::{collections::HashMap, process::Command};

use lapce_rpc::plugin::VoltMetadata;
use serde_json::{Value, json};

use super::{find_volts, load_volt, unflatten_map};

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
            wasm: None,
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
        .output()
        .unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let (told, errors) = (text(&output.stdout), text(&output.stderr));
    let status = output.status;
    assert!(status.success(), "{status}\n{told}\n{errors}");
    assert!(told.contains("1 passed"), "no such test: {told}");
    false
}
