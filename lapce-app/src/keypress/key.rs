use floem::ui_events::{
    keyboard::{Code, Key, NamedKey},
    pointer::PointerButton,
};

use super::keymap::KeyMapKey;

#[derive(Clone, Debug)]
pub(crate) enum KeyInput {
    Keyboard {
        physical: Code,
        logical: Key,
        repeat: bool,
    },
    Pointer(PointerButton),
}

impl KeyInput {
    pub fn keymap_key(&self) -> Option<KeyMapKey> {
        if let KeyInput::Keyboard {
            repeat, logical, ..
        } = self
        {
            if *repeat
                && (matches!(
                    logical,
                    Key::Named(NamedKey::Meta)
                        | Key::Named(NamedKey::Shift)
                        | Key::Named(NamedKey::Alt)
                        | Key::Named(NamedKey::Control),
                ))
            {
                return None;
            }
        }

        Some(match self {
            KeyInput::Pointer(b) => KeyMapKey::Pointer(*b),
            KeyInput::Keyboard {
                physical, logical, ..
            } => match logical {
                Key::Named(NamedKey::Unidentified | NamedKey::Dead) => {
                    KeyMapKey::Physical(*physical)
                }
                logical => KeyMapKey::Logical(logical.clone()),
            },
        })
    }
}
