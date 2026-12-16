use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

use super::{
    key::KeyInput,
    keymap::{KeyMapKey, KeyMapPress, Os},
};

#[derive(Clone, Debug)]
pub struct KeyPress {
    pub(super) key: KeyInput,
    pub(super) mods: Modifiers,
}

impl KeyPress {
    /// The press as bindings write it, or `None` for a press no binding can name yet (a dead or
    /// unidentified key) or a repeated modifier.
    pub fn typed_form(&self) -> Option<KeyMapPress> {
        self.typed_and_base(Os::CURRENT).0
    }

    /// Every press a binding can match this one by, in order: the typed form, then the base form
    /// when it differs.
    pub fn forms(&self) -> Vec<KeyMapPress> {
        self.forms_on(Os::CURRENT)
    }

    pub(super) fn forms_on(&self, os: Os) -> Vec<KeyMapPress> {
        let (typed, base) = self.typed_and_base(os);
        let mut forms: Vec<_> = typed.into_iter().collect();
        if let Some(base) = base {
            if !forms.contains(&base) {
                forms.push(base);
            }
        }
        forms
    }

    fn typed_and_base(&self, os: Os) -> (Option<KeyMapPress>, Option<KeyMapPress>) {
        let mods = self.mods;
        let (physical, logical, own) = match &self.key {
            KeyInput::Pointer(button) => {
                let press = KeyMapPress {
                    key: KeyMapKey::Pointer(*button),
                    mods,
                };
                return (Some(press), None);
            }
            KeyInput::Keyboard {
                repeat: true,
                logical:
                    Key::Named(
                        NamedKey::Meta
                        | NamedKey::Shift
                        | NamedKey::Alt
                        | NamedKey::Control,
                    ),
                ..
            } => return (None, None),
            KeyInput::Keyboard {
                physical,
                logical,
                key_without_modifiers,
                ..
            } => (*physical, logical, key_without_modifiers),
        };
        match logical {
            Key::Character(c) => (
                Some(typed(c, own, mods, os)),
                Some(base(physical, own, mods)),
            ),
            Key::Named(NamedKey::Dead | NamedKey::Unidentified) => {
                (None, Some(base(physical, own, mods)))
            }
            named => {
                let press = KeyMapPress {
                    key: KeyMapKey::Logical(named.clone()),
                    mods,
                };
                (Some(press), None)
            }
        }
    }
}

fn character(c: String) -> KeyMapKey {
    KeyMapKey::Logical(Key::Character(c.into()))
}

/// The character `c` with the modifiers that did not make it. A character that is the key's own
/// apart from case keeps every modifier, so Caps Lock does not change it.
fn typed(c: &str, own: &Key, mods: Modifiers, os: Os) -> KeyMapPress {
    let lower = c.to_lowercase();
    if matches!(own, Key::Character(own) if own.to_lowercase() == lower) {
        return KeyMapPress {
            key: character(lower),
            mods,
        };
    }
    let mut made = Modifiers::SHIFT;
    match os {
        Os::MacOs if !mods.intersects(Modifiers::CONTROL | Modifiers::META) => {
            made |= Modifiers::ALT;
        }
        Os::Windows if mods.contains(Modifiers::CONTROL | Modifiers::ALT) => {
            made |= Modifiers::CONTROL | Modifiers::ALT;
        }
        _ => {}
    }
    KeyMapPress {
        key: character(c.to_string()),
        mods: mods.difference(made),
    }
}

/// The key's own character with every modifier, or its physical code when it has none.
fn base(physical: Code, own: &Key, mods: Modifiers) -> KeyMapPress {
    let key = match own {
        Key::Character(own) => character(own.to_lowercase()),
        _ => KeyMapKey::Physical(physical),
    };
    KeyMapPress { key, mods }
}

#[cfg(test)]
mod tests {
    use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use super::KeyPress;
    use crate::keypress::{
        key::KeyInput,
        keymap::{KeyMapKey, KeyMapPress, Os},
    };

    /// A press as winit reports it: physical code, logical key, the key's own key, modifiers.
    fn press(code: Code, logical: Key, own: Key, mods: Modifiers) -> KeyPress {
        KeyPress {
            key: KeyInput::Keyboard {
                physical: code,
                logical,
                key_without_modifiers: own,
                repeat: false,
            },
            mods,
        }
    }

    fn chr(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn bindings(written: &[&str]) -> Vec<KeyMapPress> {
        written
            .iter()
            .map(|w| KeyMapPress::parse(w).unwrap().remove(0))
            .collect()
    }

    #[test]
    fn a_press_matches_the_character_it_types_and_its_own_key() {
        let shift = Modifiers::SHIFT;
        let ctrl = Modifiers::CONTROL;
        let alt = Modifiers::ALT;
        let unidentified = Key::Named(NamedKey::Unidentified);
        for (what, os, press, forms) in [
            (
                "German Ctrl+Shift+7",
                Os::Linux,
                press(Code::Digit7, chr("/"), chr("7"), ctrl | shift),
                &["ctrl+/", "ctrl+shift+7"][..],
            ),
            (
                "US Shift+4",
                Os::Linux,
                press(Code::Digit4, chr("$"), chr("4"), shift),
                &["$", "shift+4"],
            ),
            (
                "French Shift+1",
                Os::Linux,
                press(Code::Digit1, chr("1"), chr("&"), shift),
                &["1", "shift+&"],
            ),
            (
                "Swiss German Shift+4",
                Os::Linux,
                press(Code::Digit4, chr("ç"), chr("4"), shift),
                &["ç", "shift+4"],
            ),
            (
                "German Shift+Ü",
                Os::Linux,
                press(Code::BracketLeft, chr("Ü"), chr("ü"), shift),
                &["shift+ü"],
            ),
            (
                "Shift+P",
                Os::Linux,
                press(Code::KeyP, chr("P"), chr("p"), shift),
                &["shift+p"],
            ),
            (
                "Caps Lock with Ctrl+P",
                Os::Linux,
                press(Code::KeyP, chr("P"), chr("p"), ctrl),
                &["ctrl+p"],
            ),
            (
                "Shift+Space",
                Os::Linux,
                press(Code::Space, chr(" "), chr(" "), shift),
                &["shift+space"],
            ),
            (
                "numpad Shift+*",
                Os::Linux,
                press(Code::NumpadMultiply, chr("*"), chr("*"), shift),
                &["shift+*"],
            ),
            (
                "German Shift+Backquote, a dead key's own key",
                Os::Linux,
                press(Code::Backquote, chr("°"), unidentified, shift),
                &["°", "shift+[Backquote]"],
            ),
            (
                "German macOS Option+8",
                Os::MacOs,
                press(Code::Digit8, chr("{"), chr("8"), alt),
                &["{", "alt+8"],
            ),
            (
                "US macOS Option+[",
                Os::MacOs,
                press(Code::BracketLeft, chr("“"), chr("["), alt),
                &["“", "alt+["],
            ),
            (
                "US macOS Ctrl+Option+Shift+[",
                Os::MacOs,
                press(Code::BracketLeft, chr("{"), chr("["), ctrl | alt | shift),
                &["ctrl+alt+{", "ctrl+alt+shift+["],
            ),
            (
                "German Windows left Ctrl+Alt+8",
                Os::Windows,
                press(Code::Digit8, chr("{"), chr("8"), ctrl | alt),
                &["{", "ctrl+alt+8"],
            ),
            (
                "German Linux Ctrl+Alt+8",
                Os::Linux,
                press(Code::Digit8, chr("8"), chr("8"), ctrl | alt),
                &["ctrl+alt+8"],
            ),
        ] {
            assert_eq!(press.forms_on(os), bindings(forms), "{what}");
        }
    }

    #[test]
    fn a_named_dead_or_unidentified_press_has_one_form() {
        let unidentified = Key::Named(NamedKey::Unidentified);
        for (what, press, form) in [
            (
                "Shift+Tab",
                press(
                    Code::Tab,
                    Key::Named(NamedKey::Tab),
                    Key::Named(NamedKey::Tab),
                    Modifiers::SHIFT,
                ),
                KeyMapPress::parse("shift+tab").unwrap().remove(0),
            ),
            (
                "German dead Backquote",
                press(
                    Code::Backquote,
                    Key::Named(NamedKey::Dead),
                    unidentified.clone(),
                    Modifiers::empty(),
                ),
                KeyMapPress {
                    key: KeyMapKey::Physical(Code::Backquote),
                    mods: Modifiers::empty(),
                },
            ),
            (
                "KeyQ after a dead key",
                press(Code::KeyQ, unidentified, chr("q"), Modifiers::empty()),
                KeyMapPress::parse("q").unwrap().remove(0),
            ),
        ] {
            for os in [Os::Linux, Os::MacOs, Os::Windows] {
                assert_eq!(press.forms_on(os), vec![form.clone()], "{what} {os:?}");
            }
        }
    }
}
