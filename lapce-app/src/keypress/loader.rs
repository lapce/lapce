use anyhow::{Result, anyhow};
use indexmap::IndexMap;
use lapce_core::mode::Modes;
use tracing::{debug, warn};

use super::keymap::{KeyMap, KeyMapPress};

/// The keys the shipped defaults were written with before they were written as typed, and the
/// key each is written with now. A `-command` entry keyed the old way still removes the default.
const OLD_SPELLINGS: [(&str, &str); 14] = [
    ("ctrl+shift+-", "ctrl+_"),
    ("shift+;", ":"),
    ("shift+6", "^"),
    ("shift+4", "$"),
    ("shift+.", ">"),
    ("shift+,", "<"),
    ("shift+8", "*"),
    ("shift+5", "%"),
    ("] shift+0", "] )"),
    ("[ shift+9", "[ ("),
    ("] shift+]", "] }"),
    ("[ shift+[", "[ {"),
    ("meta+shift+\\", "meta+|"),
    ("ctrl+shift+\\", "ctrl+|"),
];

/// Each binding under every prefix of its key, with the order it loaded in.
pub type KeyMaps = IndexMap<Vec<KeyMapPress>, Vec<(usize, KeyMap)>>;

pub struct KeyMapLoader {
    keymaps: KeyMaps,
    command_keymaps: IndexMap<String, Vec<KeyMap>>,
    loaded: usize,
    warnings: Vec<String>,
}

impl KeyMapLoader {
    pub fn new() -> Self {
        Self {
            keymaps: Default::default(),
            command_keymaps: Default::default(),
            loaded: 0,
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
                Ok(Some(keymap)) => keymap,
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

            let current_keymaps =
                self.command_keymaps.entry(command.clone()).or_default();
            if bind {
                current_keymaps.push(keymap.clone());
                let order = self.loaded;
                self.loaded += 1;
                for i in 1..keymap.key.len() + 1 {
                    let key = keymap.key[..i].to_vec();
                    self.keymaps
                        .entry(key)
                        .or_default()
                        .push((order, keymap.clone()));
                }
            } else {
                let is_keymap = |k: &KeyMap, key: &[KeyMapPress]| -> bool {
                    k.when == keymap.when && k.modes == keymap.modes && k.key == key
                };
                let key =
                    if current_keymaps.iter().any(|k| is_keymap(k, &keymap.key)) {
                        keymap.key.clone()
                    } else {
                        new_spelling(&keymap.key)
                            .unwrap_or_else(|| keymap.key.clone())
                    };
                if let Some(index) =
                    current_keymaps.iter().position(|k| is_keymap(k, &key))
                {
                    current_keymaps.remove(index);
                }
                for i in 1..key.len() + 1 {
                    if let Some(keymaps) = self.keymaps.get_mut(&key[..i])
                        && let Some(index) = keymaps.iter().position(|(_, k)| {
                            k.command == command && is_keymap(k, &key)
                        })
                    {
                        keymaps.remove(index);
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

    pub fn finalize(self) -> (KeyMaps, IndexMap<String, Vec<KeyMap>>) {
        let Self {
            keymaps: map,
            command_keymaps: command_map,
            ..
        } = self;

        (map, command_map)
    }

    /// The binding in `toml_keymap`, or `None` for a modal binding loaded without modal editing.
    fn get_keymap(
        toml_keymap: &toml_edit::Table,
        modal: bool,
    ) -> Result<Option<KeyMap>> {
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

        let presses = KeyMapPress::parse(key)
            .map_err(|err| anyhow!("key \"{key}\" is dropped: {err}"))?;
        Ok(Some(KeyMap {
            key: presses,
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
        }))
    }
}

/// The key a shipped default is written with now, when `key` is how it was written before.
fn new_spelling(key: &[KeyMapPress]) -> Option<Vec<KeyMapPress>> {
    OLD_SPELLINGS.iter().find_map(|(old, new)| {
        (KeyMapPress::parse(old).ok().as_deref() == Some(key))
            .then(|| KeyMapPress::parse(new).ok())
            .flatten()
    })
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

    use floem::ui_events::keyboard::{Key, Modifiers};
    use itertools::Itertools;

    use super::*;
    use crate::keypress::keymap::{KeyMapKey, Os};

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
                let keymap = KeyMapLoader::get_keymap(table, true)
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
    fn a_key_in_the_old_form_loads_as_written_without_warning() {
        let loader = load(
            r#"
[[keymaps]]
key = "shift+4"
command = "line_end"
"#,
        );
        assert_eq!(loader.warnings(), [] as [String; 0]);
        let (keymaps, _) = loader.finalize();
        assert_eq!(
            keymaps.keys().cloned().collect::<Vec<_>>(),
            vec![KeyMapPress::parse("shift+4").unwrap()]
        );
    }

    /// The shipped defaults, common then non-macOS then macOS.
    const DEFAULTS: [&str; 3] = [
        include_str!("../../../defaults/keymaps-common.toml"),
        include_str!("../../../defaults/keymaps-nonmacos.toml"),
        include_str!("../../../defaults/keymaps-macos.toml"),
    ];

    #[test]
    fn a_default_unbound_by_its_old_spelling_is_removed() {
        let mut rewritten = 0;
        for file in DEFAULTS {
            let doc: toml_edit::Document = file.parse().unwrap();
            for table in doc["keymaps"].as_array_of_tables().unwrap() {
                let keymap = KeyMapLoader::get_keymap(table, true).unwrap().unwrap();
                let Some((old, _)) = OLD_SPELLINGS
                    .iter()
                    .find(|(_, new)| KeyMapPress::parse(new).unwrap() == keymap.key)
                else {
                    continue;
                };
                rewritten += 1;
                let mut unbind = toml_edit::Table::new();
                unbind.insert("key", toml_edit::value(*old));
                unbind.insert(
                    "command",
                    toml_edit::value(format!("-{}", keymap.command)),
                );
                for field in ["mode", "when"] {
                    if let Some(value) = table.get(field) {
                        unbind.insert(field, value.clone());
                    }
                }
                let mut user = toml_edit::ArrayOfTables::new();
                user.push(unbind);
                let mut user_doc = toml_edit::Document::new();
                user_doc.insert("keymaps", toml_edit::Item::ArrayOfTables(user));

                let mut loader = KeyMapLoader::new();
                loader.load_from_str(file, true, "defaults").unwrap();
                loader
                    .load_from_str(&user_doc.to_string(), true, "user")
                    .unwrap();
                let (keymaps, commands) = loader.finalize();
                let left = |k: &KeyMap| {
                    k.command == keymap.command
                        && k.key == keymap.key
                        && k.modes == keymap.modes
                        && k.when == keymap.when
                };
                assert!(
                    !commands[&keymap.command].iter().any(left),
                    "{old} left {keymap:?} bound"
                );
                assert!(
                    !keymaps.values().flatten().any(|(_, k)| left(k)),
                    "{old} left {keymap:?} under a prefix"
                );
            }
        }
        // `shift+.` and `shift+,` were each written on two defaults.
        assert_eq!(rewritten, OLD_SPELLINGS.len() + 2);
    }

    #[test]
    fn every_old_spelling_is_a_rewritten_default() {
        let defaults: Vec<_> = DEFAULTS
            .iter()
            .flat_map(|file| {
                let doc: toml_edit::Document = file.parse().unwrap();
                doc["keymaps"]
                    .as_array_of_tables()
                    .unwrap()
                    .iter()
                    .map(|t| KeyMapLoader::get_keymap(t, true).unwrap().unwrap().key)
                    .collect::<Vec<_>>()
            })
            .collect();
        for (old, new) in OLD_SPELLINGS {
            let old = KeyMapPress::parse(old).unwrap();
            let new = KeyMapPress::parse(new).unwrap();
            assert!(defaults.contains(&new), "{new:?} is not a default");
            assert!(!defaults.contains(&old), "{old:?} is still a default");
        }
    }

    #[test]
    fn a_rejected_key_drops_its_whole_binding_with_a_warning() {
        for key in [
            "ctrl+k foo",
            "ctrl+k [nosuchkey]",
            "badmod+k",
            "MouseUnimplemented",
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
    fn every_default_binding_loads_without_warning_reads_back_from_its_text_and_is_labelled_by_the_rules()
     {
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
            for press in &keymap.key {
                for os in [Os::Linux, Os::MacOs, Os::Windows] {
                    if let Some(wrong) = label_breaks_a_rule(press, os) {
                        panic!("{os:?} {press}: {wrong}");
                    }
                }
            }
        }
    }

    /// Which of the label rules `press`'s label on `os` breaks, if any.
    fn label_breaks_a_rule(press: &KeyMapPress, os: Os) -> Option<String> {
        let label = press.label_on(os);
        let (names, separator) = match os {
            Os::MacOs => (["⌃", "⇧", "⌥", "⌘"], ""),
            Os::Windows => (["Ctrl", "Shift", "Alt", "Windows"], "+"),
            Os::Linux => (["Ctrl", "Shift", "Alt", "Super"], "+"),
        };
        let mut key = label.as_str();
        for (modifier, name) in [
            Modifiers::CONTROL,
            Modifiers::SHIFT,
            Modifiers::ALT,
            Modifiers::META,
        ]
        .into_iter()
        .zip(names)
        {
            if press.mods.contains(modifier) {
                let Some(rest) = key.strip_prefix(name) else {
                    return Some(format!("{label} lacks {name} in order"));
                };
                key = rest.strip_prefix(separator).unwrap_or(rest);
            }
        }
        let plus_key = press.key == KeyMapKey::Logical(Key::Character("+".into()));
        if os == Os::MacOs && label.contains('+') && !plus_key {
            return Some(format!("{label} has a +"));
        }
        if let KeyMapKey::Logical(Key::Character(c)) = &press.key {
            if c.chars().all(char::is_alphabetic) && key != c.to_uppercase() {
                return Some(format!(
                    "{label} does not end in {}",
                    c.to_uppercase()
                ));
            }
            if press.mods.contains(Modifiers::SHIFT) {
                let unshifted = KeyMapPress {
                    key: press.key.clone(),
                    mods: press.mods - Modifiers::SHIFT,
                };
                if unshifted.label_on(os) == label {
                    return Some(format!("{label} is also the label without Shift"));
                }
            }
        }
        None
    }
}
