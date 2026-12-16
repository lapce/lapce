use floem::ui_events::keyboard::Modifiers;

use super::{key::KeyInput, keymap::KeyMapPress};

#[derive(Clone, Debug)]
pub struct KeyPress {
    pub(super) key: KeyInput,
    pub(super) mods: Modifiers,
}

impl KeyPress {
    pub fn keymap_press(&self) -> Option<KeyMapPress> {
        self.key.keymap_key().map(|key| KeyMapPress {
            key,
            mods: self.mods,
        })
    }
}

#[cfg(test)]
mod tests {
    use floem::ui_events::keyboard::{Code, Key, Location, Modifiers, NamedKey};

    use super::KeyPress;
    use crate::keypress::{key::KeyInput, keymap::KeyMapPress};

    /// A press as winit reports it.
    fn press(
        code: Code,
        logical: Key,
        unmodified: &str,
        location: Location,
        mods: Modifiers,
    ) -> KeyPress {
        KeyPress {
            key: KeyInput::Keyboard {
                physical: code,
                logical,
                location,
                key_without_modifiers: Key::Character(unmodified.into()),
                repeat: false,
            },
            mods,
        }
    }

    fn chr(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn a_press_matches_the_character_it_types() {
        let shift_ctrl = Modifiers::SHIFT.union(Modifiers::CONTROL);
        for (what, press, binding) in [
            (
                "German Ctrl+Shift+7",
                press(Code::Digit7, chr("/"), "7", Location::Standard, shift_ctrl),
                "ctrl+/",
            ),
            (
                "US Shift+4",
                press(
                    Code::Digit4,
                    chr("$"),
                    "4",
                    Location::Standard,
                    Modifiers::SHIFT,
                ),
                "$",
            ),
            (
                "Caps Lock with Ctrl+P",
                press(
                    Code::KeyP,
                    chr("P"),
                    "p",
                    Location::Standard,
                    Modifiers::CONTROL,
                ),
                "ctrl+p",
            ),
            (
                "Caps Lock with Ctrl+Shift+P",
                press(Code::KeyP, chr("P"), "p", Location::Standard, shift_ctrl),
                "ctrl+shift+p",
            ),
            (
                "numpad Shift+*",
                press(
                    Code::NumpadMultiply,
                    chr("*"),
                    "*",
                    Location::Numpad,
                    Modifiers::SHIFT,
                ),
                "*",
            ),
            (
                "Shift+Space",
                press(
                    Code::Space,
                    chr(" "),
                    " ",
                    Location::Standard,
                    Modifiers::SHIFT,
                ),
                "shift+space",
            ),
        ] {
            assert_eq!(
                press.keymap_press(),
                Some(KeyMapPress::parse(binding).unwrap().remove(0)),
                "{what}"
            );
        }
        let shift_tab = KeyPress {
            key: KeyInput::Keyboard {
                physical: Code::Tab,
                logical: Key::Named(NamedKey::Tab),
                location: Location::Standard,
                key_without_modifiers: Key::Named(NamedKey::Tab),
                repeat: false,
            },
            mods: Modifiers::SHIFT,
        };
        assert_eq!(
            shift_tab.keymap_press(),
            Some(KeyMapPress::parse("shift+tab").unwrap().remove(0))
        );
    }
}
