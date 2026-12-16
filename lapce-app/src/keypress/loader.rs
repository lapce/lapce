use anyhow::{Result, anyhow};
use indexmap::IndexMap;
use itertools::Itertools;
use lapce_core::mode::Modes;
use tracing::{debug, warn};

use super::keymap::{KeyMap, KeyMapPress};

pub struct KeyMapLoader {
    keymaps: IndexMap<Vec<KeyMapPress>, Vec<KeyMap>>,
    command_keymaps: IndexMap<String, Vec<KeyMap>>,
    warnings: Vec<String>,
}

impl KeyMapLoader {
    pub fn new() -> Self {
        Self {
            keymaps: Default::default(),
            command_keymaps: Default::default(),
            warnings: Vec::new(),
        }
    }

    /// Loads the keymaps in `s`; `source` names it in warnings.
    pub fn load_from_str<'a>(
        &'a mut self,
        s: &str,
        modal: bool,
        source: &str,
    ) -> Result<&'a mut Self> {
        let toml_keymaps: toml_edit::Document = s.parse()?;
        let toml_keymaps = toml_keymaps
            .get("keymaps")
            .and_then(|v| v.as_array_of_tables())
            .ok_or_else(|| anyhow!("no keymaps"))?;

        for toml_keymap in toml_keymaps {
            let keymap = match Self::get_keymap(toml_keymap, modal) {
                Ok(Some((keymap, written))) => {
                    if let Some(written) = written {
                        self.warn(format!(
                            "{source}: key \"{written}\" is now written \"{}\"",
                            keymap.key.iter().join(" ")
                        ));
                    }
                    keymap
                }
                Ok(None) => {
                    // Keymap ignored
                    continue;
                }
                Err(err) => {
                    self.warn(format!("{source}: {err}"));
                    continue;
                }
            };

            let (command, bind) = match keymap.command.strip_prefix('-') {
                Some(cmd) => (cmd.to_string(), false),
                None => (keymap.command.clone(), true),
            };

            let current_keymaps = self.command_keymaps.entry(command).or_default();
            if bind {
                current_keymaps.push(keymap.clone());
                for i in 1..keymap.key.len() + 1 {
                    let key = keymap.key[..i].to_vec();
                    self.keymaps.entry(key).or_default().push(keymap.clone());
                }
            } else {
                let is_keymap = |k: &KeyMap| -> bool {
                    k.when == keymap.when
                        && k.modes == keymap.modes
                        && k.key == keymap.key
                };
                if let Some(index) = current_keymaps.iter().position(is_keymap) {
                    current_keymaps.remove(index);
                }
                for i in 1..keymap.key.len() + 1 {
                    if let Some(keymaps) = self.keymaps.get_mut(&keymap.key[..i]) {
                        if let Some(index) = keymaps.iter().position(is_keymap) {
                            keymaps.remove(index);
                        }
                    }
                }
            }
        }

        Ok(self)
    }

    /// The warnings logged while loading, in order.
    #[cfg(test)]
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn warn(&mut self, warning: String) {
        warn!("{warning}");
        self.warnings.push(warning);
    }

    #[allow(clippy::type_complexity)]
    pub fn finalize(
        self,
    ) -> (
        IndexMap<Vec<KeyMapPress>, Vec<KeyMap>>,
        IndexMap<String, Vec<KeyMap>>,
    ) {
        let Self {
            keymaps: map,
            command_keymaps: command_map,
            ..
        } = self;

        (map, command_map)
    }

    /// The binding in `toml_keymap`, with its key as written when that is an older form.
    fn get_keymap(
        toml_keymap: &toml_edit::Table,
        modal: bool,
    ) -> Result<Option<(KeyMap, Option<String>)>> {
        let key = toml_keymap
            .get("key")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("no key in keymap"))?;

        let modes = get_modes(toml_keymap);
        // If not using modal editing, remove keymaps that only make sense in modal.
        if !modal
            && !modes.is_empty()
            && !modes.contains(Modes::INSERT)
            && !modes.contains(Modes::TERMINAL)
        {
            debug!("Keymap ignored: {}", key);
            return Ok(None);
        }

        let parsed = KeyMapPress::parse_binding(key)
            .map_err(|err| anyhow!("key \"{key}\" is dropped: {err}"))?;
        Ok(Some((
            KeyMap {
                key: parsed.presses,
                modes,
                when: toml_keymap
                    .get("when")
                    .and_then(|w| w.as_str())
                    .map(|w| w.to_string()),
                command: toml_keymap
                    .get("command")
                    .and_then(|c| c.as_str())
                    .map(|w| w.trim().to_string())
                    .unwrap_or_default(),
            },
            parsed.rewritten.then(|| key.to_string()),
        )))
    }
}

fn get_modes(toml_keymap: &toml_edit::Table) -> Modes {
    toml_keymap
        .get("mode")
        .and_then(|v| v.as_str())
        .map(Modes::parse)
        .unwrap_or_else(Modes::empty)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use floem::ui_events::keyboard::Key;
    use itertools::Itertools;

    use super::*;
    use crate::keypress::keymap::KeyMapKey;

    /// Every binding in the three default keymap files, in file order: key, command, `when` and
    /// modes.
    fn default_bindings() -> String {
        let mut out = String::new();
        for (name, file) in [
            (
                "common",
                include_str!("../../../defaults/keymaps-common.toml"),
            ),
            (
                "macos",
                include_str!("../../../defaults/keymaps-macos.toml"),
            ),
            (
                "nonmacos",
                include_str!("../../../defaults/keymaps-nonmacos.toml"),
            ),
        ] {
            let doc: toml_edit::Document = file.parse().unwrap();
            let tables = doc["keymaps"].as_array_of_tables().unwrap();
            for table in tables {
                let (keymap, _) = KeyMapLoader::get_keymap(table, true)
                    .unwrap()
                    .expect("modal loading keeps every binding");
                let _ = writeln!(
                    out,
                    "{name}\t{}\t{}\t{:?}\t{}",
                    keymap.key.iter().join(" "),
                    keymap.command,
                    keymap.when,
                    keymap.modes.bits(),
                );
            }
        }
        out
    }

    /// The bindings as Lapce on its earlier floem parsed them, in `default_keymaps.txt`. Set
    /// `LAPCE_RECORD_KEYMAPS=1` to write them again.
    #[test]
    fn default_keymaps_parse_as_recorded() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/keypress/default_keymaps.txt"
        );
        let got = default_bindings();
        if std::env::var_os("LAPCE_RECORD_KEYMAPS").is_some() {
            std::fs::write(path, &got).unwrap();
        }
        let want = std::fs::read_to_string(path).unwrap();
        assert_eq!(got, want);
    }

    #[test]
    fn test_keymap() {
        let keymaps = r#"
[[keymaps]]
key = "ctrl+w l l"
command = "right"
when = "n"

[[keymaps]]
key = "ctrl+w l"
command = "right"
when = "n"

[[keymaps]]
key = "ctrl+w h"
command = "left"
when = "n"

[[keymaps]]
key = "ctrl+w"
command = "left"
when = "n"

[[keymaps]]
key = "End"
command = "line_end"
when = "n"

[[keymaps]]
key = "shift+i"
command = "insert_first_non_blank"
when = "n"
        
        "#;
        let mut loader = KeyMapLoader::new();
        loader.load_from_str(keymaps, true, "test").unwrap();

        let (keymaps, _) = loader.finalize();

        // Lower case modifiers
        let keypress = KeyMapPress::parse("ctrl+w").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 4);

        let keypress = KeyMapPress::parse("ctrl+w l").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 2);

        let keypress = KeyMapPress::parse("ctrl+w h").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 1);

        let keypress = KeyMapPress::parse("ctrl+w l l").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 1);

        let keypress = KeyMapPress::parse("end").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 1);

        // Upper case modifiers
        let keypress = KeyMapPress::parse("Ctrl+w").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 4);

        let keypress = KeyMapPress::parse("Ctrl+w l").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 2);

        let keypress = KeyMapPress::parse("Ctrl+w h").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 1);

        let keypress = KeyMapPress::parse("Ctrl+w l l").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 1);

        let keypress = KeyMapPress::parse("End").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 1);

        // No modifier
        let keypress = KeyMapPress::parse("shift+i").unwrap();
        assert_eq!(keymaps.get(&keypress).unwrap().len(), 1);

        let keypress = KeyMapPress::parse("Ctrl++").unwrap();
        assert_eq!(
            keypress[0].key,
            KeyMapKey::Logical(Key::Character("+".into()))
        );

        let keypress = KeyMapPress::parse("+").unwrap();
        assert_eq!(
            keypress[0].key,
            KeyMapKey::Logical(Key::Character("+".into()))
        );
    }

    fn load(keymaps: &str) -> KeyMapLoader {
        let mut loader = KeyMapLoader::new();
        loader
            .load_from_str(keymaps, true, "my/keymaps.toml")
            .unwrap();
        loader
    }

    #[test]
    fn a_key_in_the_old_form_loads_as_the_new_with_one_warning() {
        let loader = load(
            r#"
[[keymaps]]
key = "shift+4"
command = "line_end"
"#,
        );
        assert_eq!(
            loader.warnings(),
            ["my/keymaps.toml: key \"shift+4\" is now written \"$\""]
        );
        let (keymaps, _) = loader.finalize();
        assert_eq!(
            keymaps.keys().cloned().collect::<Vec<_>>(),
            vec![KeyMapPress::parse("$").unwrap()]
        );
    }

    #[test]
    fn a_rejected_key_drops_its_whole_binding_with_a_warning() {
        for key in [
            "ctrl+k foo",
            "ctrl+k [nosuchkey]",
            "badmod+k",
            "MouseForward",
        ] {
            let loader = load(&format!(
                "[[keymaps]]\nkey = \"{key}\"\ncommand = \"line_end\"\n"
            ));
            assert_eq!(loader.warnings().len(), 1, "{key}: {:?}", loader.warnings());
            assert!(
                loader.warnings()[0].starts_with("my/keymaps.toml: ")
                    && loader.warnings()[0].contains(key),
                "{key}: {:?}",
                loader.warnings()
            );
            let (keymaps, commands) = loader.finalize();
            assert!(
                keymaps.is_empty() && commands.is_empty(),
                "{key}: {keymaps:?}"
            );
        }
    }

    #[test]
    fn every_default_binding_loads_without_warning_and_reads_back_from_its_label() {
        let mut loader = KeyMapLoader::new();
        for (name, file) in [
            (
                "common",
                include_str!("../../../defaults/keymaps-common.toml"),
            ),
            (
                "macos",
                include_str!("../../../defaults/keymaps-macos.toml"),
            ),
            (
                "nonmacos",
                include_str!("../../../defaults/keymaps-nonmacos.toml"),
            ),
        ] {
            loader.load_from_str(file, true, name).unwrap();
        }
        assert_eq!(loader.warnings(), [] as [String; 0]);
        let (_, commands) = loader.finalize();
        for keymap in commands.values().flatten() {
            let written = keymap.key.iter().join(" ");
            assert_eq!(
                KeyMapPress::parse(&written).ok().as_ref(),
                Some(&keymap.key),
                "{written}"
            );
            if !cfg!(target_os = "macos") {
                let label = keymap.key.iter().map(|k| k.label()).join(" ");
                assert_eq!(
                    KeyMapPress::parse(&label).ok().as_ref(),
                    Some(&keymap.key),
                    "{label}"
                );
            }
        }
    }
}
