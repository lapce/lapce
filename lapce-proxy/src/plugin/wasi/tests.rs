use std::{collections::HashMap, process::Command, time::Duration};

use lapce_rpc::{
    core::{CoreNotification, CoreRpc, CoreRpcHandler},
    plugin::VoltMetadata,
    proxy::ProxyRpcHandler,
};
use serde_json::{Value, json};

use super::{find_volts, load_volt, start_volt, unflatten_map};
use crate::plugin::PluginCatalogRpcHandler;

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
fn volt(end: &str) -> String {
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

/// Runs a [`volt`] in a process of its own, as one that ends Lapce would end the other tests too,
/// and fails unless it is told of two messages. `test` is the test that calls this.
fn takes_two_messages(test: &str, end: &str) {
    const IN_CHILD: &str = "LAPCE_TEST_VOLT";
    if std::env::var_os(IN_CHILD).is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("plugin::wasi::tests::{test}")])
            .arg("--nocapture")
            .env(IN_CHILD, "1")
            .output()
            .unwrap();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let (told, errors) = (text(&output.stdout), text(&output.stderr));
        let status = output.status;
        assert!(status.success(), "{status}\n{told}\n{errors}");
        assert!(told.contains("1 passed"), "no such test: {told}");
        return;
    }

    let folder = tempfile::tempdir().unwrap();
    let wasm = folder.path().join("volt.wat");
    std::fs::write(&wasm, volt(end)).unwrap();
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
        dir: Some(folder.path().to_path_buf()),
        activation: None,
        config: None,
    };
    let core_rpc = CoreRpcHandler::new();
    let catalog =
        PluginCatalogRpcHandler::new(core_rpc.clone(), ProxyRpcHandler::new());
    start_volt(None, None, catalog, meta).unwrap();
    for message in ["message 1", "message 2"] {
        loop {
            let rpc = core_rpc.rx().recv_timeout(Duration::from_secs(60));
            let rpc =
                rpc.unwrap_or_else(|_| panic!("the volt never told {message}"));
            if let CoreRpc::Notification(rpc) = rpc
                && let CoreNotification::ShowMessage { message: told, .. } = *rpc
            {
                assert_eq!(told.message, message);
                break;
            }
        }
    }
}

#[test]
fn a_volt_that_has_read_its_stdin_empty_is_given_the_next_message() {
    takes_two_messages(
        "a_volt_that_has_read_its_stdin_empty_is_given_the_next_message",
        "",
    );
}

#[test]
fn a_volt_that_exits_does_not_end_lapce() {
    takes_two_messages(
        "a_volt_that_exits_does_not_end_lapce",
        "(call $proc_exit (i32.const 1))",
    );
}

#[test]
fn a_volt_that_panics_does_not_end_lapce() {
    takes_two_messages("a_volt_that_panics_does_not_end_lapce", "unreachable");
}
