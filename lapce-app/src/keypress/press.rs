use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
use unicode_width::UnicodeWidthChar;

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
    /// unidentified key) or a repeated modifier. By position, a US character key's press is
    /// written as on a US layout.
    pub fn typed_form(&self, by_position: bool) -> Option<KeyMapPress> {
        self.typed_form_on(Os::CURRENT, by_position)
    }

    fn typed_form_on(&self, os: Os, by_position: bool) -> Option<KeyMapPress> {
        by_position
            .then(|| self.position_typed())
            .flatten()
            .or_else(|| self.typed_and_base(os).0)
    }

    /// The press the shortcut recorder writes: the typed form when it loads back as itself, or a
    /// lone modifier, which the recorder shows while the rest of the press is held. A letter key
    /// whose own character is not Latin is written as its US letter, whatever the modifiers, and
    /// a dead key or a key with no character as its physical code. By position, a US character
    /// key's press is written as on a US layout, whatever the modifiers.
    pub fn recorded(&self, by_position: bool) -> Option<KeyMapPress> {
        self.recorded_on(Os::CURRENT, by_position)
    }

    pub(super) fn recorded_on(
        &self,
        os: Os,
        by_position: bool,
    ) -> Option<KeyMapPress> {
        by_position
            .then(|| self.position_typed())
            .flatten()
            .or_else(|| self.us_letter())
            .or_else(|| self.us_sign().map(|[typed, _]| typed))
            .or_else(|| self.typed_and_base(os).0.filter(|_| !self.is_dead()))
            .or_else(|| self.physical())
            .filter(|press| press.reads_back() || press.is_modifiers())
    }

    /// Every press a binding can match this one by, in order: the typed form, the base form when
    /// it differs, a non-Latin letter key's US letter and the US press of a key with an input
    /// method's sign unless the focus takes the text a plain or Shift-only press types, then the
    /// key's physical code.
    ///
    /// By position, a press on a US character key has its US typed form and its physical code,
    /// except a plain or Shift-only press where the focus takes text, so typing never runs a
    /// binding by position.
    pub fn forms(&self, takes_text: bool, by_position: bool) -> Vec<KeyMapPress> {
        self.forms_by(Os::CURRENT, takes_text, by_position)
    }

    pub(super) fn forms_by(
        &self,
        os: Os,
        takes_text: bool,
        by_position: bool,
    ) -> Vec<KeyMapPress> {
        let command = self
            .mods
            .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
        if by_position
            && (command || !takes_text)
            && let Some(typed) = self.position_typed()
        {
            let mut forms = vec![typed];
            if let Some(physical) = self.physical()
                && !forms.contains(&physical)
            {
                forms.push(physical);
            }
            return forms;
        }
        self.forms_in(os, takes_text)
    }

    /// The typed form of the US character for this key and Shift, or `None` off the US
    /// character keys.
    fn position_typed(&self) -> Option<KeyMapPress> {
        let KeyInput::Keyboard { physical, .. } = &self.key else {
            return None;
        };
        let (_, alone, shifted) =
            US_KEYS.iter().find(|(code, ..)| code == physical)?;
        let c = if self.mods.contains(Modifiers::SHIFT) {
            shifted
        } else {
            alone
        };
        // On a US layout only Shift makes a character key's character, on every OS.
        Some(typed(
            c,
            &Key::Character((*alone).into()),
            self.mods,
            Os::Linux,
        ))
    }

    pub(super) fn forms_in(&self, os: Os, takes_text: bool) -> Vec<KeyMapPress> {
        let mut forms = self.forms_on(os);
        let command = self
            .mods
            .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
        if let Some(letter) = self.us_letter()
            && (command || !takes_text)
            && !forms.contains(&letter)
        {
            forms.push(letter);
        }
        if command || !takes_text {
            for sign in self.us_sign().into_iter().flatten() {
                if !forms.contains(&sign) {
                    forms.push(sign);
                }
            }
        }
        if let Some(physical) = self.physical()
            && !forms.contains(&physical)
        {
            forms.push(physical);
        }
        forms
    }

    /// Whether the key is a dead key, which leaves an accent pending for the next press.
    pub fn is_dead(&self) -> bool {
        matches!(
            &self.key,
            KeyInput::Keyboard {
                logical: Key::Named(NamedKey::Dead),
                ..
            }
        )
    }

    /// Whether the press gives a character to a focus waiting for one: a character or dead key
    /// with no Ctrl, Alt or Meta held.
    pub fn gives_a_character(&self) -> bool {
        matches!(
            &self.key,
            KeyInput::Keyboard {
                logical: Key::Character(_) | Key::Named(NamedKey::Dead),
                ..
            }
        ) && !self
            .mods
            .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
    }

    /// Whether the press types a character, with AltGr or Option too. By position a US character
    /// key does not with Option, which is a modifier there.
    pub fn types_a_character(&self, by_position: bool) -> bool {
        self.types_a_character_on(Os::CURRENT, by_position)
    }

    fn types_a_character_on(&self, os: Os, by_position: bool) -> bool {
        let is_character = matches!(
            &self.key,
            KeyInput::Keyboard {
                logical: Key::Character(_) | Key::Named(NamedKey::Dead),
                ..
            }
        );
        let command = Modifiers::CONTROL | Modifiers::ALT | Modifiers::META;
        is_character
            && self
                .typed_form_on(os, by_position)
                .is_none_or(|press| !press.mods.intersects(command))
    }

    /// The key's code with the modifiers as reported, or `None` for a pointer button, a key the
    /// platform did not identify, or a repeated modifier.
    fn physical(&self) -> Option<KeyMapPress> {
        match &self.key {
            KeyInput::Keyboard { physical, .. }
                if *physical != Code::Unidentified && !self.repeated_modifier() =>
            {
                Some(KeyMapPress {
                    key: KeyMapKey::Physical(*physical),
                    mods: self.mods,
                })
            }
            _ => None,
        }
    }

    /// Whether the key is one that is held for another, as Shift is.
    pub fn is_modifier(&self) -> bool {
        matches!(
            &self.key,
            KeyInput::Keyboard {
                logical: Key::Named(
                    NamedKey::Meta
                        | NamedKey::Shift
                        | NamedKey::Alt
                        | NamedKey::AltGraph
                        | NamedKey::Control
                ),
                ..
            }
        )
    }

    fn repeated_modifier(&self) -> bool {
        matches!(
            &self.key,
            KeyInput::Keyboard {
                repeat: true,
                logical: Key::Named(
                    NamedKey::Meta
                        | NamedKey::Shift
                        | NamedKey::Alt
                        | NamedKey::Control
                ),
                ..
            }
        )
    }

    /// The US letter of a KeyA to KeyZ press whose own character is not ASCII, with every
    /// modifier.
    fn us_letter(&self) -> Option<KeyMapPress> {
        let KeyInput::Keyboard {
            physical,
            key_without_modifiers: Key::Character(own),
            ..
        } = &self.key
        else {
            return None;
        };
        if own.is_ascii() {
            return None;
        }
        let letter = US_KEYS
            .iter()
            .find(|(code, alone, _)| {
                code == physical && alone.chars().all(|c| c.is_ascii_lowercase())
            })
            .map(|(_, letter, _)| *letter)?;
        Some(KeyMapPress {
            key: character(letter.to_string()),
            mods: self.mods,
        })
    }

    /// The press on a US layout of a key with a sign of an input method's: `、` is on the
    /// backslash's key under macOS' Pinyin, whatever is held, and `（` on the 9's with Shift. Then
    /// the same key by its character without Shift, with every modifier.
    fn us_sign(&self) -> Option<[KeyMapPress; 2]> {
        let KeyInput::Keyboard {
            physical,
            logical: Key::Character(typed),
            key_without_modifiers: Key::Character(own),
            ..
        } = &self.key
        else {
            return None;
        };
        // An accented letter is narrow, and is what a binding names.
        let is_wide = |c: char| c.width() == Some(2);
        let own = own.chars().next()?;
        let typed = typed.chars().next()?;
        // Option types some of these signs on a US layout, and Shift the dot on a Spanish one.
        let is_sign = is_wide(own)
            || "·₩¥ˇˋˊ˙".contains(own)
            || !self.mods.contains(Modifiers::ALT)
                && (is_wide(typed) || "¥…—".contains(typed));
        if !is_sign {
            return None;
        }
        let (_, alone, _) = US_KEYS.iter().find(|(code, ..)| code == physical)?;
        let base = KeyMapPress {
            key: character(alone.to_string()),
            mods: self.mods,
        };
        Some([self.position_typed()?, base])
    }

    pub(super) fn forms_on(&self, os: Os) -> Vec<KeyMapPress> {
        let (typed, base) = self.typed_and_base(os);
        let mut forms: Vec<_> = typed.into_iter().collect();
        if let Some(base) = base
            && !forms.contains(&base)
        {
            forms.push(base);
        }
        forms
    }

    fn typed_and_base(&self, os: Os) -> (Option<KeyMapPress>, Option<KeyMapPress>) {
        let mods = self.mods;
        if self.repeated_modifier() {
            return (None, None);
        }
        let (physical, logical, own, dead_char) = match &self.key {
            KeyInput::Pointer(button) => {
                let press = KeyMapPress {
                    key: KeyMapKey::Pointer(*button),
                    mods,
                };
                return (Some(press), None);
            }
            KeyInput::Keyboard {
                physical,
                logical,
                key_without_modifiers,
                dead_char,
                ..
            } => (*physical, logical, key_without_modifiers, *dead_char),
        };
        match (logical, dead_char) {
            (Key::Character(c), _) => (
                Some(typed(c, own, mods, os)),
                Some(base(physical, own, mods)),
            ),
            (Key::Named(NamedKey::Dead), Some(c)) => (
                Some(typed(&c.to_string(), own, mods, os)),
                Some(base(physical, own, mods)),
            ),
            (Key::Named(NamedKey::Dead | NamedKey::Unidentified), _) => {
                (None, Some(base(physical, own, mods)))
            }
            (named, _) => {
                let press = KeyMapPress {
                    key: KeyMapKey::Logical(named.clone()),
                    mods,
                };
                (Some(press), None)
            }
        }
    }
}

/// The 47 character keys of the US ANSI layout: code, character alone, character with Shift.
const US_KEYS: [(Code, &str, &str); 47] = [
    (Code::Backquote, "`", "~"),
    (Code::Digit1, "1", "!"),
    (Code::Digit2, "2", "@"),
    (Code::Digit3, "3", "#"),
    (Code::Digit4, "4", "$"),
    (Code::Digit5, "5", "%"),
    (Code::Digit6, "6", "^"),
    (Code::Digit7, "7", "&"),
    (Code::Digit8, "8", "*"),
    (Code::Digit9, "9", "("),
    (Code::Digit0, "0", ")"),
    (Code::Minus, "-", "_"),
    (Code::Equal, "=", "+"),
    (Code::BracketLeft, "[", "{"),
    (Code::BracketRight, "]", "}"),
    (Code::Backslash, "\\", "|"),
    (Code::Semicolon, ";", ":"),
    (Code::Quote, "'", "\""),
    (Code::Comma, ",", "<"),
    (Code::Period, ".", ">"),
    (Code::Slash, "/", "?"),
    (Code::KeyA, "a", "A"),
    (Code::KeyB, "b", "B"),
    (Code::KeyC, "c", "C"),
    (Code::KeyD, "d", "D"),
    (Code::KeyE, "e", "E"),
    (Code::KeyF, "f", "F"),
    (Code::KeyG, "g", "G"),
    (Code::KeyH, "h", "H"),
    (Code::KeyI, "i", "I"),
    (Code::KeyJ, "j", "J"),
    (Code::KeyK, "k", "K"),
    (Code::KeyL, "l", "L"),
    (Code::KeyM, "m", "M"),
    (Code::KeyN, "n", "N"),
    (Code::KeyO, "o", "O"),
    (Code::KeyP, "p", "P"),
    (Code::KeyQ, "q", "Q"),
    (Code::KeyR, "r", "R"),
    (Code::KeyS, "s", "S"),
    (Code::KeyT, "t", "T"),
    (Code::KeyU, "u", "U"),
    (Code::KeyV, "v", "V"),
    (Code::KeyW, "w", "W"),
    (Code::KeyX, "x", "X"),
    (Code::KeyY, "y", "Y"),
    (Code::KeyZ, "z", "Z"),
];

fn character(c: String) -> KeyMapKey {
    KeyMapKey::Logical(Key::Character(c))
}

/// The character `c` with the modifiers that did not make it. A character that is the key's own
/// apart from case keeps every modifier, so Caps Lock does not change it. Another upper-case
/// letter is lower-cased and keeps Shift.
fn typed(c: &str, own: &Key, mods: Modifiers, os: Os) -> KeyMapPress {
    let lower = c.to_lowercase();
    if matches!(own, Key::Character(own) if own.to_lowercase() == lower) {
        return KeyMapPress {
            key: character(lower),
            mods,
        };
    }
    // An upper-case letter whose lower case is one character: Turkish `İ` lower-cases to two,
    // which no binding can name.
    let upper = c.chars().count() == 1 && lower != c && lower.chars().count() == 1;
    let (c, mut made) = if upper {
        (lower, Modifiers::empty())
    } else {
        (c.to_string(), Modifiers::SHIFT)
    };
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
        key: character(c),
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
    use std::collections::HashMap;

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
                dead_char: None,
                repeat: false,
            },
            mods,
        }
    }

    /// A dead key press with its character `c`.
    fn dead_press(code: Code, c: char, own: Key, mods: Modifiers) -> KeyPress {
        let mut press = press(code, Key::Named(NamedKey::Dead), own, mods);
        if let KeyInput::Keyboard { dead_char, .. } = &mut press.key {
            *dead_char = Some(c);
        }
        press
    }

    fn chr(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn a_press_types_a_character_unless_a_modifier_makes_it_a_shortcut() {
        const ALTGR: Modifiers = Modifiers::ALT_GRAPH;
        let ctrl_alt = Modifiers::CONTROL | Modifiers::ALT;
        let bracket = |code, own, mods| press(code, chr("]"), chr(own), mods);
        for (press, os, by_position, types) in [
            (
                press(Code::KeyJ, chr("j"), chr("j"), Modifiers::empty()),
                Os::Linux,
                false,
                true,
            ),
            (
                press(Code::KeyJ, chr("J"), chr("j"), Modifiers::SHIFT),
                Os::Linux,
                false,
                true,
            ),
            (
                press(Code::KeyJ, chr("j"), chr("j"), Modifiers::CONTROL),
                Os::Linux,
                false,
                false,
            ),
            (
                press(Code::KeyJ, chr("j"), chr("j"), Modifiers::META),
                Os::MacOs,
                false,
                false,
            ),
            (
                press(Code::KeyJ, chr("j"), chr("j"), Modifiers::ALT),
                Os::Linux,
                false,
                false,
            ),
            (
                press(
                    Code::Enter,
                    Key::Named(NamedKey::Enter),
                    Key::Named(NamedKey::Enter),
                    Modifiers::empty(),
                ),
                Os::Linux,
                false,
                false,
            ),
            // German: AltGr+9, which Windows can tell as Ctrl+Alt, and Option+6.
            (bracket(Code::Digit9, "9", ALTGR), Os::Linux, false, true),
            (
                bracket(Code::Digit9, "9", Modifiers::empty()),
                Os::Linux,
                false,
                true,
            ),
            (
                bracket(Code::Digit9, "9", ctrl_alt),
                Os::Windows,
                false,
                true,
            ),
            (
                bracket(Code::Digit9, "9", ctrl_alt),
                Os::Linux,
                false,
                false,
            ),
            (
                bracket(Code::Digit6, "6", Modifiers::ALT),
                Os::MacOs,
                false,
                true,
            ),
            (
                bracket(Code::Digit6, "6", Modifiers::ALT | Modifiers::META),
                Os::MacOs,
                false,
                false,
            ),
            // By position Option is a modifier of the US character.
            (
                bracket(Code::Digit6, "6", Modifiers::ALT),
                Os::MacOs,
                true,
                false,
            ),
        ] {
            let told = press.types_a_character_on(os, by_position);
            assert_eq!(
                told, types,
                "{press:?} on {os:?}, by position: {by_position}"
            );
        }
    }

    /// Each binding's press.
    fn bindings(written: &[&str]) -> Vec<KeyMapPress> {
        written
            .iter()
            .map(|w| KeyMapPress::parse(w).unwrap().remove(0))
            .collect()
    }

    /// `forms` with the press's physical form after them, when it is not among them.
    fn and_physical(
        press: &KeyPress,
        mut forms: Vec<KeyMapPress>,
    ) -> Vec<KeyMapPress> {
        if let Some(physical) = press.physical()
            && !forms.contains(&physical)
        {
            forms.push(physical);
        }
        forms
    }

    #[test]
    fn a_press_matches_the_character_it_types_and_its_own_key() {
        let shift = Modifiers::SHIFT;
        let ctrl = Modifiers::CONTROL;
        let alt = Modifiers::ALT;
        let meta = Modifiers::META;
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
                "US macOS Option+Shift+A",
                Os::MacOs,
                press(Code::KeyA, chr("Å"), chr("a"), alt | shift),
                &["shift+å", "alt+shift+a"],
            ),
            (
                "Bopomofo macOS Shift+A",
                Os::MacOs,
                press(Code::KeyA, chr("A"), chr("ㄇ"), shift),
                &["shift+a", "shift+ㄇ"],
            ),
            (
                "Bopomofo macOS Cmd+Shift+A",
                Os::MacOs,
                press(Code::KeyA, chr("A"), chr("ㄇ"), meta | shift),
                &["meta+shift+a", "meta+shift+ㄇ"],
            ),
            (
                "German Linux Ctrl+Alt+8",
                Os::Linux,
                press(Code::Digit8, chr("8"), chr("8"), ctrl | alt),
                &["ctrl+alt+8"],
            ),
            (
                "German Windows Ctrl+Shift+7, Ctrl alone not taken as AltGr",
                Os::Windows,
                press(Code::Digit7, chr("/"), chr("7"), ctrl | shift),
                &["ctrl+/", "ctrl+shift+7"],
            ),
        ] {
            assert_eq!(press.forms_on(os), bindings(forms), "{what}");
        }
    }

    #[test]
    fn the_recorder_writes_the_typed_form_when_it_loads_back() {
        let unidentified = Key::Named(NamedKey::Unidentified);
        let control = Key::Named(NamedKey::Control);
        for (what, press, recorded) in [
            (
                "German Ctrl+Shift+7",
                press(
                    Code::Digit7,
                    chr("/"),
                    chr("7"),
                    Modifiers::CONTROL | Modifiers::SHIFT,
                ),
                Some(KeyMapPress::parse("ctrl+/").unwrap().remove(0)),
            ),
            (
                "German dead Backquote, by its code",
                press(
                    Code::Backquote,
                    Key::Named(NamedKey::Dead),
                    unidentified,
                    Modifiers::empty(),
                ),
                Some(KeyMapPress::parse("[Backquote]").unwrap().remove(0)),
            ),
            (
                "Turkish Shift+I, which types `İ`",
                press(Code::Quote, chr("İ"), chr("i"), Modifiers::SHIFT),
                None,
            ),
            (
                "Ctrl alone",
                press(
                    Code::ControlLeft,
                    control.clone(),
                    control.clone(),
                    Modifiers::CONTROL,
                ),
                Some(KeyMapPress {
                    key: KeyMapKey::Logical(control),
                    mods: Modifiers::CONTROL,
                }),
            ),
        ] {
            assert_eq!(press.recorded_on(Os::Linux, false), recorded, "{what}");
        }
    }

    #[test]
    fn an_upper_case_letter_that_lower_cases_to_two_keeps_its_case_and_drops_shift()
    {
        // Turkish Shift+I types `İ`, whose lower case is `i` and a combining dot.
        let press = press(Code::Quote, chr("İ"), chr("i"), Modifiers::SHIFT);
        assert_eq!(
            press.forms_on(Os::Linux),
            vec![
                KeyMapPress {
                    key: KeyMapKey::Logical(chr("İ")),
                    mods: Modifiers::empty(),
                },
                KeyMapPress::parse("shift+i").unwrap().remove(0),
            ]
        );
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

    /// A binding as a fixture writes it; `[Code]` is the physical key.
    fn fixture_form(written: &str) -> KeyMapPress {
        match written.rfind('[').filter(|_| written.ends_with(']')) {
            Some(at) => KeyMapPress {
                key: KeyMapKey::Physical(
                    written[at + 1..written.len() - 1].parse().unwrap(),
                ),
                ..KeyMapPress::parse(&format!("{}a", &written[..at]))
                    .unwrap()
                    .remove(0)
            },
            None => KeyMapPress::parse(written).unwrap().remove(0),
        }
    }

    /// Modifiers as a fixture writes them, `-` for none.
    fn fixture_mods(written: &str) -> Modifiers {
        match written {
            "-" => Modifiers::empty(),
            mods => KeyMapPress::parse(&format!("{mods}+a")).unwrap()[0].mods,
        }
    }

    /// A key as the probe fixture writes it: `char:<c>`, `named:<Name>`, `dead:<c>` or
    /// `unidentified`.
    fn probe_key(written: &str) -> Key {
        match written.split_once(':') {
            Some(("char", c)) => chr(c),
            Some(("named", name)) => Key::Named(name.parse().unwrap()),
            Some(("dead", _)) => Key::Named(NamedKey::Dead),
            _ if written == "unidentified" => Key::Named(NamedKey::Unidentified),
            _ => panic!("unknown key {written}"),
        }
    }

    /// The probe's rows for us, de, fr, es and us intl: layout, case, the press winit reported,
    /// and its forms.
    fn probed() -> Vec<(&'static str, &'static str, KeyPress, Vec<&'static str>)> {
        probe_rows(include_str!("testdata/probe_presses.tsv"))
    }

    /// The rows of a probe fixture.
    fn probe_rows(
        fixture: &'static str,
    ) -> Vec<(&'static str, &'static str, KeyPress, Vec<&'static str>)> {
        fixture
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                let (code, own, mods) =
                    (f[2].parse().unwrap(), probe_key(f[4]), fixture_mods(f[5]));
                let press = match f[3].strip_prefix("dead:") {
                    Some(c) => dead_press(code, c.parse().unwrap(), own, mods),
                    None => press(code, probe_key(f[3]), own, mods),
                };
                (f[0], f[1], press, f[6..].to_vec())
            })
            .collect()
    }

    #[test]
    fn every_probed_press_has_the_forms_its_row_lists() {
        let rows = probed();
        let mut layouts: Vec<_> = rows.iter().map(|row| row.0).collect();
        layouts.dedup();
        assert_eq!(layouts, ["de", "es", "fr", "us", "us_intl"]);
        let wrong: Vec<_> = rows
            .iter()
            .filter_map(|(layout, case, press, forms)| {
                let want: Vec<_> = forms.iter().map(|f| fixture_form(f)).collect();
                let got = press.forms_on(Os::Linux);
                (got != want)
                    .then(|| format!("{layout} {case}: {got:?}, want {forms:?}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// What a key types, as VS Code records it.
    #[derive(Clone, Debug, PartialEq)]
    enum Typed {
        Nothing,
        Char(String),
        Dead,
    }

    /// A key's characters alone, with Shift, with AltGr (Option on macOS) and with both.
    type Chars = [Typed; 4];

    /// VS Code's recorded layouts: each layout's keys and their characters.
    fn vscode_keys() -> HashMap<&'static str, HashMap<Code, Chars>> {
        let mut layouts: HashMap<_, HashMap<_, _>> = HashMap::new();
        for line in include_str!("testdata/vscode_keys.tsv").lines() {
            if line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            let typed = |field: &str| match field {
                "" => Typed::Nothing,
                dead if dead.starts_with("dead:") => Typed::Dead,
                c => Typed::Char(c.to_string()),
            };
            layouts.entry(f[0]).or_default().insert(
                f[1].parse().unwrap(),
                [typed(f[2]), typed(f[3]), typed(f[4]), typed(f[5])],
            );
        }
        layouts
    }

    /// The press winit builds for `code` held with `mods` (and AltGr on Linux), or `None` when
    /// the key types nothing. X11 heeds Shift and AltGr; macOS heeds Shift, and Option unless
    /// Ctrl or Cmd is held.
    fn synthesise(
        os: Os,
        code: Code,
        chars: &Chars,
        mods: Modifiers,
        altgr: bool,
    ) -> Option<KeyPress> {
        let shift = mods.contains(Modifiers::SHIFT);
        let option = match os {
            Os::MacOs => {
                mods.contains(Modifiers::ALT)
                    && !mods.intersects(Modifiers::CONTROL | Modifiers::META)
            }
            _ => altgr,
        };
        let logical = match &chars[usize::from(shift) + 2 * usize::from(option)] {
            Typed::Nothing => return None,
            Typed::Dead => Key::Named(NamedKey::Dead),
            Typed::Char(c) => chr(c),
        };
        let own = match &chars[0] {
            Typed::Char(c) => chr(c),
            _ => Key::Named(NamedKey::Unidentified),
        };
        Some(press(code, logical, own, mods))
    }

    #[test]
    fn synthesised_presses_are_the_presses_the_probe_recorded() {
        let vscode = vscode_keys();
        let rows = probed();
        // German has no VS Code table: its keys alone, with Shift and with AltGr come from the
        // probe, and its other rows are checked against them.
        let mut german: HashMap<Code, Chars> = HashMap::new();
        for (layout, case, press, _) in &rows {
            let KeyInput::Keyboard {
                physical, logical, ..
            } = &press.key
            else {
                continue;
            };
            let typed = match logical {
                Key::Character(c) => Typed::Char(c.to_string()),
                Key::Named(NamedKey::Dead) => Typed::Dead,
                _ => continue,
            };
            let slot = match case.rsplit_once(' ').map(|(_, mods)| mods) {
                Some("none") => 0,
                Some("Shift") => 1,
                Some("AltGr") => 2,
                _ => continue,
            };
            if *layout == "de"
                && !case.starts_with("dead")
                && !case.starts_with("caps")
            {
                german
                    .entry(*physical)
                    .or_insert_with(|| std::array::from_fn(|_| Typed::Nothing))
                    [slot] = typed;
            }
        }
        let mut checked = 0;
        let mut wrong = Vec::new();
        let russian = probe_rows(include_str!("testdata/probe_presses_ru.tsv"));
        for (layout, case, press, _) in rows.iter().chain(&russian) {
            let table = match *layout {
                "us" => &vscode["linux_en_us"],
                "de" => &german,
                "ru" => &vscode["linux_ru"],
                _ => continue,
            };
            let KeyInput::Keyboard {
                physical,
                logical,
                key_without_modifiers,
                ..
            } = &press.key
            else {
                continue;
            };
            if case.starts_with("dead") || case.starts_with("caps") {
                continue;
            }
            let Some(chars) = table.get(physical) else {
                continue;
            };
            // VS Code's en_us and ru tables have a third level on IntlBackslash that xkb's us
            // and ru lack.
            if matches!(*layout, "us" | "ru")
                && *physical == Code::IntlBackslash
                && case.ends_with("AltGr")
            {
                continue;
            }
            let synthesised = synthesise(
                Os::Linux,
                *physical,
                chars,
                press.mods,
                case.ends_with("AltGr"),
            );
            let recorded = (logical, key_without_modifiers);
            match synthesised.as_ref().map(|p| &p.key) {
                Some(KeyInput::Keyboard {
                    logical,
                    key_without_modifiers,
                    ..
                }) if (logical, key_without_modifiers) == recorded => {}
                other => wrong.push(format!(
                    "{layout} {case}: {other:?}, recorded {recorded:?}"
                )),
            }
            checked += 1;
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert!(checked > 200, "checked {checked} rows");
    }

    #[test]
    fn bopomofo_upper_case_letters_keep_shift() {
        let keys = &vscode_keys()["mac_zh_hant"];
        let shift = Modifiers::SHIFT;
        let cmd_shift = Modifiers::META | Modifiers::SHIFT;
        for (mods, forms, not) in [
            (shift, ["shift+a", "shift+ㄇ"], "a"),
            (cmd_shift, ["meta+shift+a", "meta+shift+ㄇ"], "meta+a"),
        ] {
            let press =
                synthesise(Os::MacOs, Code::KeyA, &keys[&Code::KeyA], mods, false)
                    .unwrap();
            let got = press.forms_on(Os::MacOs);
            assert_eq!(got, bindings(&forms), "{mods:?}");
            assert!(!got.contains(&fixture_form(not)), "{mods:?} matches {not}");
        }
    }

    /// The US characters Shift types on the keys VS Code names by their unshifted character.
    const US_SHIFTED: [(&str, &str); 21] = [
        ("`", "~"),
        ("1", "!"),
        ("2", "@"),
        ("3", "#"),
        ("4", "$"),
        ("5", "%"),
        ("6", "^"),
        ("7", "&"),
        ("8", "*"),
        ("9", "("),
        ("0", ")"),
        ("-", "_"),
        ("=", "+"),
        ("[", "{"),
        ("]", "}"),
        ("\\", "|"),
        (";", ":"),
        ("'", "\""),
        (",", "<"),
        (".", ">"),
        ("/", "?"),
    ];

    /// The bindings VS Code's KeyCode combination is spelled as in Lapce: as written, and a
    /// Shift combination on a US symbol also as the shifted character. A numpad key has none.
    fn vscode_spellings(combination: &str) -> Vec<KeyMapPress> {
        let (mods, key) = match combination.strip_suffix("++") {
            Some(mods) => (mods, "+"),
            None => combination.rsplit_once('+').unwrap_or(("", combination)),
        };
        let mods = fixture_mods(if mods.is_empty() { "-" } else { mods });
        let key = match key {
            "UpArrow" => "up".to_string(),
            numpad if numpad.starts_with("NumPad") => return Vec::new(),
            key => key.to_lowercase(),
        };
        let mut spellings = vec![KeyMapPress {
            mods,
            ..fixture_form(&key)
        }];
        if mods.contains(Modifiers::SHIFT)
            && let Some((_, shifted)) =
                US_SHIFTED.iter().find(|(base, _)| *base == key)
        {
            spellings.push(KeyMapPress {
                mods: mods.difference(Modifiers::SHIFT),
                ..fixture_form(shifted)
            });
        }
        spellings
    }

    /// Why Lapce and VS Code differ on a press, or `None` when no rule says.
    #[allow(clippy::too_many_arguments)]
    fn rule(
        os: Os,
        takes_text: bool,
        code: Code,
        press: &KeyPress,
        combinations: &[&str],
        vscode_only: Option<&[KeyMapPress]>,
        lapce_only: Option<&KeyMapPress>,
        vscode: &[KeyMapPress],
    ) -> Option<&'static str> {
        let KeyInput::Keyboard {
            logical,
            key_without_modifiers: own,
            ..
        } = &press.key
        else {
            unreachable!()
        };
        let mods = press.mods;
        let (typed, base) = press.typed_and_base(os);
        let ctrl_alt = Modifiers::CONTROL | Modifiers::ALT;
        Some(if format!("{code:?}").starts_with("Numpad") {
            // VS Code names numpad keys apart; Lapce matches the character they type.
            "numpad"
        } else if combinations.is_empty() {
            // VS Code binds a key no KeyCode names by its scan code only.
            "no-keycode"
        } else if matches!(logical, Key::Named(NamedKey::Dead))
            || !matches!(own, Key::Character(_))
        {
            "dead-key"
        } else if os == Os::Linux && mods.contains(ctrl_alt) {
            // VS Code's Linux tables read Ctrl+Alt as AltGr; winit on X11 does not.
            "linux-ctrl-alt"
        } else if os == Os::MacOs && mods.contains(ctrl_alt) {
            // VS Code types Option's character with Ctrl held; winit heeds Shift only then.
            "mac-ctrl-option"
        } else if press.us_letter().is_none()
            && matches!(own, Key::Character(own) if !own.is_ascii())
        {
            // VS Code names a non-letter key whose own character is not Latin by its US key;
            // Lapce by the character it types, and by its US press when that is an input
            // method's sign.
            "non-latin-symbol"
        } else if os == Os::MacOs
            && mods.contains(Modifiers::ALT | Modifiers::SHIFT)
            && (vscode_only
                .is_some_and(|c| c.iter().any(|c| c.mods.contains(Modifiers::ALT)))
                || lapce_only.is_some_and(|form| Some(form) == base.as_ref()))
        {
            // VS Code binds Option+Shift on a key by the character Shift types on it, where
            // Lapce has the Option character and the key's own.
            "option-shift"
        } else if let Some(spellings) = vscode_only
            && takes_text
            && !mods
                .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
            && press
                .us_letter()
                .is_some_and(|letter| spellings.contains(&letter))
        {
            // Typing a non-Latin letter where text goes runs no Latin binding.
            "taking-text"
        } else if vscode_only.is_some() {
            return None;
        } else {
            let form = lapce_only?;
            if Some(form) == base.as_ref()
                && typed.as_ref().is_some_and(|t| vscode.contains(t))
            {
                // Lapce keeps the key's own form as well as the typed one.
                "base-kept"
            } else if Some(form) == typed.as_ref()
                && base.as_ref().is_some_and(|b| vscode.contains(b))
            {
                // VS Code matches the key by its US position only.
                "typed-by-position"
            } else {
                return None;
            }
        })
    }

    /// Every difference between Lapce's forms, in a focus that takes text or not, and VS Code's
    /// combinations on its recorded layouts, one line each: layout, press, side, binding, rule.
    fn vscode_differences(combinations: &str, takes_text: bool) -> String {
        let keys = vscode_keys();
        let mut out = String::new();
        for line in combinations.lines() {
            if line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            let (layout, hw, combinations) = (f[0], f[1], &f[2..]);
            let os = if layout.starts_with("mac") {
                Os::MacOs
            } else {
                Os::Linux
            };
            let (mods, code) = hw.rsplit_once('+').unwrap_or(("", hw));
            let mods = fixture_mods(if mods.is_empty() { "-" } else { mods });
            let code: Code = code.parse().unwrap();
            let chars = &keys[layout][&code];
            let Some(press) = synthesise(os, code, chars, mods, false) else {
                continue;
            };
            let forms = press.forms_in(os, takes_text);
            let spelled: Vec<Vec<KeyMapPress>> =
                combinations.iter().map(|c| vscode_spellings(c)).collect();
            let vscode: Vec<KeyMapPress> =
                spelled.iter().flatten().cloned().collect();
            let mut line = |side: &str, binding: &str, rule: Option<&str>| {
                let rule = rule.unwrap_or("UNEXPLAINED");
                out.push_str(&format!(
                    "{layout}\t{hw}\t{side}\t{binding}\t{rule}\n"
                ));
            };
            for (combination, spellings) in combinations.iter().zip(&spelled) {
                if !spellings.iter().any(|s| forms.contains(s)) {
                    let why = rule(
                        os,
                        takes_text,
                        code,
                        &press,
                        combinations,
                        Some(spellings),
                        None,
                        &vscode,
                    );
                    line("vscode", combination, why);
                }
            }
            let (typed, base) = press.typed_and_base(os);
            for form in &forms {
                // VS Code matches the physical code too, by its dispatching string.
                if vscode.contains(form)
                    || (Some(form) == press.physical().as_ref()
                        && Some(form) != base.as_ref())
                {
                    continue;
                }
                if Some(form) == typed.as_ref() && unnameable(os, &press, form) {
                    continue;
                }
                if Some(form) == base.as_ref() && own_not_ascii(&press, form) {
                    continue;
                }
                let why = rule(
                    os,
                    takes_text,
                    code,
                    &press,
                    combinations,
                    None,
                    Some(form),
                    &vscode,
                );
                line("lapce", &form.to_string(), why);
            }
        }
        out
    }

    /// Whether `typed` is a character VS Code has no KeyCode for: not ASCII, or made with
    /// Option. Such a form must be the character the press types.
    fn unnameable(os: Os, press: &KeyPress, typed: &KeyMapPress) -> bool {
        let KeyInput::Keyboard {
            logical: Key::Character(c),
            ..
        } = &press.key
        else {
            return false;
        };
        let option = os == Os::MacOs
            && press.mods.contains(Modifiers::ALT)
            && !press.mods.intersects(Modifiers::CONTROL | Modifiers::META);
        let KeyMapKey::Logical(Key::Character(form)) = &typed.key else {
            return false;
        };
        (!form.is_ascii() || option) && (form == c || *form == c.to_lowercase())
    }

    /// Whether `base` is a letter key's own character and that is not ASCII, which VS Code has
    /// no KeyCode for: the key's US letter names it instead.
    fn own_not_ascii(press: &KeyPress, base: &KeyMapPress) -> bool {
        if press.us_letter().is_none() {
            return false;
        }
        let KeyInput::Keyboard {
            key_without_modifiers: Key::Character(own),
            ..
        } = &press.key
        else {
            return false;
        };
        !own.is_ascii()
            && base.key == KeyMapKey::Logical(Key::Character(own.to_lowercase()))
    }

    /// Writes `got` to `path` when `variable` is set, then checks it has no unexplained line
    /// and equals the file.
    fn check_differences(path: &str, variable: &str, got: &str) {
        if std::env::var_os(variable).is_some() {
            std::fs::write(path, got).unwrap();
        }
        let unexplained: Vec<_> =
            got.lines().filter(|l| l.ends_with("UNEXPLAINED")).collect();
        assert!(unexplained.is_empty(), "{unexplained:#?}");
        assert_eq!(got, std::fs::read_to_string(path).unwrap());
    }

    /// Lapce's forms on non-Latin layouts against VS Code's, in a focus that does not take text
    /// and one that does, in `vscode_non_latin_differences.tsv`. Set
    /// `LAPCE_RECORD_VSCODE_DIFFERENCES=1` to write them again.
    #[test]
    fn on_non_latin_layouts_lapce_differs_from_vscode_only_where_a_rule_says() {
        let combinations =
            include_str!("testdata/vscode_non_latin_combinations.tsv");
        let mut got = String::from(
            "# Where Lapce's forms and VS Code's KeyCode combinations differ on the layouts in\n\
             # vscode_non_latin_combinations.tsv (MIT, see vscode-LICENSE.txt), in a focus that\n\
             # does not take text and one that does. Columns: focus, layout, press, the side with\n\
             # the extra binding, the binding, and the rule that makes it.\n",
        );
        for (focus, takes_text) in [("command", false), ("text", true)] {
            for line in vscode_differences(combinations, takes_text).lines() {
                got.push_str(&format!("{focus}\t{line}\n"));
            }
        }
        check_differences(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/keypress/testdata/vscode_non_latin_differences.tsv"
            ),
            "LAPCE_RECORD_VSCODE_DIFFERENCES",
            &got,
        );
    }

    /// The differences from VS Code, each with its rule, in `vscode_differences.tsv`. Set
    /// `LAPCE_RECORD_VSCODE_DIFFERENCES=1` to write them again. On these Latin layouts the
    /// focus makes no difference.
    #[test]
    fn lapce_differs_from_vscode_only_where_a_rule_says() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/keypress/testdata/vscode_differences.tsv"
        );
        let combinations = include_str!("testdata/vscode_combinations.tsv");
        let differences = vscode_differences(combinations, false);
        assert_eq!(differences, vscode_differences(combinations, true));
        let got = format!(
            "# Where Lapce's forms and VS Code's KeyCode combinations differ on the layouts in\n\
             # vscode_keys.tsv (MIT, see vscode-LICENSE.txt). Columns: layout, press, the side with\n\
             # the extra binding, the binding, and the rule that makes it.\n{differences}"
        );
        check_differences(path, "LAPCE_RECORD_VSCODE_DIFFERENCES", &got);
    }

    /// The probe's press for `layout` and `case`.
    fn probe(layout: &str, case: &str) -> KeyPress {
        probed()
            .into_iter()
            .find(|row| (row.0, row.1) == (layout, case))
            .unwrap()
            .2
    }

    /// VS Code's dispatching string is the physical form: code, modifiers as held.
    #[test]
    fn the_physical_form_is_vscode_dispatching_string() {
        let keys = vscode_keys();
        let unidentified = Key::Named(NamedKey::Unidentified);
        let mut checked = 0;
        let mut wrong = Vec::new();
        for line in include_str!("testdata/vscode_dispatch.tsv").lines() {
            if line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            let (layout, hw, dispatch) = (f[0], f[1], f[2]);
            let os = if layout.starts_with("mac") {
                Os::MacOs
            } else {
                Os::Linux
            };
            let (mods, code) = hw.rsplit_once('+').unwrap_or(("", hw));
            let mods = fixture_mods(if mods.is_empty() { "-" } else { mods });
            let code: Code = code.parse().unwrap();
            let press = synthesise(os, code, &keys[layout][&code], mods, false)
                .unwrap_or_else(|| {
                    press(code, unidentified.clone(), unidentified.clone(), mods)
                });
            let want = KeyMapPress::parse(dispatch).unwrap().remove(0);
            let forms = press.forms_in(os, false);
            if press.physical().as_ref() != Some(&want) || !forms.contains(&want) {
                wrong.push(format!("{layout} {hw}: {forms:?}, want {dispatch}"));
            }
            checked += 1;
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert!(checked > 2000, "checked {checked} rows");
    }

    /// X11 reports no modifier for AltGr, so German AltGr+KeyQ, which types `@`, matches a
    /// plain `[KeyQ]`. VS Code reads AltGr as Ctrl+Alt there.
    #[test]
    fn german_altgr_q_has_the_physical_form_of_plain_q() {
        let press = probe("de", "KeyQ AltGr");
        let plain_q = fixture_form("[KeyQ]");
        assert_eq!(press.physical(), Some(plain_q.clone()));
        assert!(press.forms_in(Os::Linux, true).contains(&plain_q));
    }

    #[test]
    fn a_dead_key_records_as_its_code_which_matches_it() {
        let press = probe("de", "Backquote none");
        let recorded = press.recorded_on(Os::Linux, false).unwrap();
        assert_eq!(recorded, fixture_form("[Backquote]"));
        let loaded = KeyMapPress::parse(&recorded.to_string()).unwrap().remove(0);
        assert_eq!(loaded, recorded);
        assert!(press.forms_in(Os::Linux, false).contains(&loaded));
        // A dead key whose own key is a character still records as its code.
        assert_eq!(
            probe("us_intl", "Digit6 Shift").recorded_on(Os::Linux, false),
            Some(fixture_form("shift+[Digit6]"))
        );
        // A press with a character records as before.
        assert_eq!(
            probe("de", "KeyQ AltGr").recorded_on(Os::Linux, false),
            Some(fixture_form("@"))
        );
    }

    /// By position, a press's typed form is the same press's on US with the setting off, for
    /// VS Code's recorded layouts and the probe's. The US characters are VS Code's linux en_us.
    #[test]
    fn by_position_a_press_types_what_it_would_on_us() {
        let keys = vscode_keys();
        let us = &keys["linux_en_us"];
        let on_us = |code: Code, mods: Modifiers| {
            synthesise(Os::Linux, code, &us[&code], mods, false)
                .and_then(|press| press.typed_and_base(Os::Linux).0)
        };
        let mut presses = Vec::new();
        for line in include_str!("testdata/vscode_combinations.tsv")
            .lines()
            .chain(
                include_str!("testdata/vscode_non_latin_combinations.tsv").lines(),
            )
        {
            if line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            let (layout, hw) = (f[0], f[1]);
            if !matches!(
                layout,
                "linux_de_ch"
                    | "linux_en_uk"
                    | "linux_ru"
                    | "mac_de_ch"
                    | "mac_zh_hant"
            ) {
                continue;
            }
            let os = if layout.starts_with("mac") {
                Os::MacOs
            } else {
                Os::Linux
            };
            let (mods, code) = hw.rsplit_once('+').unwrap_or(("", hw));
            let mods = fixture_mods(if mods.is_empty() { "-" } else { mods });
            let code: Code = code.parse().unwrap();
            if let Some(press) =
                synthesise(os, code, &keys[layout][&code], mods, false)
            {
                presses.push((format!("{layout} {hw}"), os, press));
            }
        }
        for (layout, case, press, _) in probed() {
            if layout != "us" {
                presses.push((format!("{layout} {case}"), Os::Linux, press));
            }
        }
        let mut checked = 0;
        let mut wrong = Vec::new();
        for (what, os, press) in &presses {
            let KeyInput::Keyboard { physical, .. } = &press.key else {
                continue;
            };
            if !us.contains_key(physical)
                || !super::US_KEYS.iter().any(|(c, ..)| c == physical)
            {
                continue;
            }
            let want = on_us(*physical, press.mods);
            let got = press.forms_by(*os, false, true);
            if got.first() != want.as_ref()
                || got.get(1) != press.physical().as_ref()
            {
                wrong.push(format!("{what}: {got:?}, want {want:?}"));
            }
            checked += 1;
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert!(checked > 1500, "checked {checked}");
    }

    #[test]
    fn by_position_keys_off_the_us_character_keys_keep_their_forms() {
        let tab = Key::Named(NamedKey::Tab);
        for (what, press) in [
            (
                "German IntlBackslash",
                press(Code::IntlBackslash, chr("<"), chr("<"), Modifiers::CONTROL),
            ),
            (
                "Numpad1",
                press(Code::Numpad1, chr("1"), chr("1"), Modifiers::CONTROL),
            ),
            (
                "Tab",
                press(Code::Tab, tab.clone(), tab, Modifiers::CONTROL),
            ),
        ] {
            for takes_text in [false, true] {
                assert_eq!(
                    press.forms_by(Os::Linux, takes_text, true),
                    press.forms_in(Os::Linux, takes_text),
                    "{what}"
                );
            }
        }
    }

    #[test]
    fn by_position_the_recorder_writes_the_us_press() {
        // German Ctrl plus the Slash key types `-`; German KeyY types `z`.
        for (what, press, recorded) in [
            (
                "German Ctrl plus the - key",
                press(Code::Slash, chr("-"), chr("-"), Modifiers::CONTROL),
                "ctrl+/",
            ),
            (
                "German KeyY",
                press(Code::KeyY, chr("z"), chr("z"), Modifiers::empty()),
                "y",
            ),
        ] {
            let form = press.recorded_on(Os::Linux, true).unwrap();
            assert_eq!(form, fixture_form(recorded), "{what}");
            let loaded = KeyMapPress::parse(&form.to_string()).unwrap().remove(0);
            assert_eq!(loaded, form, "{what} reads back");
            assert!(
                press.forms_by(Os::Linux, false, true).contains(&loaded),
                "{what}"
            );
        }
    }

    #[test]
    fn a_repeated_modifier_has_no_forms_and_an_unidentified_key_no_physical_form() {
        let shift = Key::Named(NamedKey::Shift);
        let repeated_shift = KeyPress {
            key: KeyInput::Keyboard {
                physical: Code::ShiftLeft,
                logical: shift.clone(),
                key_without_modifiers: shift,
                dead_char: None,
                repeat: true,
            },
            mods: Modifiers::SHIFT,
        };
        assert_eq!(repeated_shift.physical(), None);
        assert_eq!(repeated_shift.forms_in(Os::Linux, false), Vec::new());
        let unidentified =
            press(Code::Unidentified, chr("a"), chr("a"), Modifiers::empty());
        assert_eq!(unidentified.physical(), None);
        assert!(
            !unidentified
                .forms_in(Os::Linux, false)
                .iter()
                .any(|form| matches!(form.key, KeyMapKey::Physical(_)))
        );
    }

    #[test]
    fn every_probed_russian_press_has_the_forms_its_row_lists() {
        let rows = probe_rows(include_str!("testdata/probe_presses_ru.tsv"));
        assert!(rows.iter().all(|row| row.0 == "ru") && !rows.is_empty());
        let command = Modifiers::CONTROL | Modifiers::ALT | Modifiers::META;
        let wrong: Vec<_> = rows
            .iter()
            .filter_map(|(_, case, press, forms)| {
                let not_text: Vec<_> =
                    forms.iter().map(|f| fixture_form(f)).collect();
                // Taking text, a plain or Shift-only press loses its US letter.
                let text: Vec<_> = if press.mods.intersects(command) {
                    not_text.clone()
                } else {
                    not_text
                        .iter()
                        .filter(|f| Some(*f) != press.us_letter().as_ref())
                        .cloned()
                        .collect()
                };
                let got = (
                    press.forms_in(Os::Linux, false),
                    press.forms_in(Os::Linux, true),
                );
                let want =
                    (and_physical(press, not_text), and_physical(press, text));
                (got != want).then(|| format!("{case}: {got:?}, want {forms:?}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_latin_press_has_the_same_forms_in_any_focus() {
        let wrong: Vec<_> = probed()
            .iter()
            .filter_map(|(layout, case, press, _)| {
                let forms = and_physical(press, press.forms_on(Os::Linux));
                let in_focus =
                    [false, true].map(|text| press.forms_in(Os::Linux, text));
                (in_focus != [forms.clone(), forms])
                    .then(|| format!("{layout} {case}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Letter keys whose own character is ASCII punctuation or a non-Latin letter among Latin
    /// ones, from xkb-data 2.42: `symbols/gr` (`simple`) AD01 is `semicolon colon`, and
    /// `symbols/tr` (`basic`) AD08 is `idotless I`.
    #[test]
    fn greek_q_has_no_q_form_and_turkish_dotless_i_has_an_i_form() {
        let ctrl = Modifiers::CONTROL;
        let greek_ctrl_q = press(Code::KeyQ, chr(";"), chr(";"), ctrl);
        let turkish_ctrl_i = press(Code::KeyI, chr("ı"), chr("ı"), ctrl);
        let turkish_i = press(Code::KeyI, chr("ı"), chr("ı"), Modifiers::empty());
        assert_eq!(
            greek_ctrl_q.forms_in(Os::Linux, false),
            bindings(&["ctrl+;", "ctrl+[KeyQ]"])
        );
        assert_eq!(
            turkish_ctrl_i.forms_in(Os::Linux, true),
            bindings(&["ctrl+ı", "ctrl+i", "ctrl+[KeyI]"])
        );
        assert_eq!(
            turkish_i.forms_in(Os::Linux, true),
            bindings(&["ı", "[KeyI]"])
        );
        assert_eq!(
            turkish_i.forms_in(Os::Linux, false),
            bindings(&["ı", "i", "[KeyI]"])
        );
    }

    /// The layout under macOS' Pinyin gives a sign key its Chinese sign, with Cmd and Ctrl too.
    #[test]
    fn a_sign_key_of_an_input_methods_layout_is_its_us_key_in_a_shortcut() {
        let cases = [
            (Code::Backslash, "、", "、", Modifiers::META, "Meta+\\"),
            (Code::Backquote, "·", "·", Modifiers::CONTROL, "Ctrl+`"),
            (Code::Comma, "，", "，", Modifiers::META, "Meta+,"),
            (Code::BracketLeft, "【", "【", Modifiers::META, "Meta+["),
            (
                Code::Semicolon,
                "；",
                "；",
                Modifiers::META | Modifiers::ALT,
                "Meta+Alt+;",
            ),
        ];
        for (code, logical, own, mods, us) in cases {
            let press = press(code, chr(logical), chr(own), mods);
            let us = KeyMapPress::parse(us).unwrap().remove(0);
            for takes_text in [true, false] {
                let forms = press.forms_by(Os::MacOs, takes_text, false);
                assert!(forms.contains(&us), "{own}: {forms:?}");
            }
            let recorded = press.recorded_on(Os::MacOs, false);
            assert_eq!(recorded, Some(us), "{own}");
        }
        // A binding names a key with Shift by either of its characters.
        let mods = Modifiers::META | Modifiers::SHIFT;
        let press = press(Code::BracketLeft, chr("「"), chr("【"), mods);
        let forms = press.forms_by(Os::MacOs, true, false);
        for us in ["Meta+Shift+[", "Meta+{"] {
            let us = KeyMapPress::parse(us).unwrap().remove(0);
            assert!(forms.contains(&us), "{us:?}: {forms:?}");
        }
    }

    /// The layout under macOS' Pinyin types some signs with Shift alone.
    #[test]
    fn a_sign_that_shift_types_on_an_input_methods_layout_is_its_us_sign() {
        let shift = Modifiers::SHIFT;
        let cases = [
            (Code::Digit4, "¥", "4", shift, "$"),
            (Code::Digit6, "……", "6", shift, "^"),
            (Code::Digit9, "（", "9", shift, "("),
            (Code::Minus, "——", "-", shift | Modifiers::CONTROL, "Ctrl+_"),
            // Zhuyin's tones, and the key of the backquote in Korean.
            (Code::Digit3, "ˇ", "ˇ", Modifiers::META, "Meta+3"),
            (Code::Backquote, "₩", "₩", Modifiers::CONTROL, "Ctrl+`"),
        ];
        for (code, logical, own, mods, us) in cases {
            let press = press(code, chr(logical), chr(own), mods);
            let us = KeyMapPress::parse(us).unwrap().remove(0);
            let forms = press.forms_by(Os::MacOs, false, false);
            assert!(forms.contains(&us), "{logical}: {forms:?}");
            assert_eq!(press.recorded_on(Os::MacOs, false), Some(us));
        }
    }

    /// A US layout types `¥` with Option, and a Spanish one `·` with Shift.
    #[test]
    fn a_sign_of_a_western_layout_is_itself() {
        let cases = [
            (Code::KeyY, "¥", "y", Modifiers::ALT),
            (Code::Semicolon, "…", ";", Modifiers::ALT),
            (Code::Digit3, "·", "3", Modifiers::SHIFT),
        ];
        for (code, logical, own, mods) in cases {
            let press = press(code, chr(logical), chr(own), mods);
            let by_itself = KeyMapPress::parse(logical).unwrap().remove(0);
            assert_eq!(press.recorded_on(Os::MacOs, false), Some(by_itself));
            let number = KeyMapPress::parse("#").unwrap().remove(0);
            assert!(!press.forms_by(Os::MacOs, false, false).contains(&number));
        }
    }

    #[test]
    fn typing_a_sign_of_an_input_methods_layout_is_no_shortcut() {
        let semicolon = KeyMapPress::parse(";").unwrap().remove(0);
        let press = press(Code::Semicolon, chr("；"), chr("；"), Modifiers::empty());
        let forms = press.forms_by(Os::MacOs, true, false);
        assert!(!forms.contains(&semicolon), "{forms:?}");
        let forms = press.forms_by(Os::MacOs, false, false);
        assert!(
            forms.contains(&semicolon),
            "where nothing takes text: {forms:?}"
        );
    }

    /// A letter with an accent has a key of its own, which a binding can name.
    #[test]
    fn a_key_with_an_accented_letter_is_not_its_us_sign() {
        for (code, own) in [(Code::Semicolon, "ö"), (Code::Digit2, "é")] {
            let press = press(code, chr(own), chr(own), Modifiers::META);
            let forms = press.forms_by(Os::MacOs, true, false);
            let us = |us: &str| KeyMapPress::parse(us).unwrap().remove(0);
            assert!(
                !forms.contains(&us("Meta+;")) && !forms.contains(&us("Meta+2"))
            );
            assert_eq!(
                press.recorded_on(Os::MacOs, false),
                Some(us(&format!("Meta+{own}")))
            );
        }
    }

    #[test]
    fn the_recorder_writes_a_non_latin_letter_key_as_its_us_letter() {
        let russian_ctrl_a =
            press(Code::KeyA, chr("ф"), chr("ф"), Modifiers::CONTROL);
        let russian_j = press(Code::KeyJ, chr("о"), chr("о"), Modifiers::empty());
        let semicolon =
            press(Code::Semicolon, chr("ж"), chr("ж"), Modifiers::CONTROL);
        for (what, press, recorded) in [
            ("Russian Ctrl+KeyA", &russian_ctrl_a, "ctrl+a"),
            ("Russian KeyJ", &russian_j, "j"),
            ("Russian Ctrl+Semicolon", &semicolon, "ctrl+ж"),
        ] {
            let form = press.recorded_on(Os::Linux, false).unwrap();
            assert_eq!(form, fixture_form(recorded), "{what}");
            let loaded = KeyMapPress::parse(&form.to_string()).unwrap().remove(0);
            assert_eq!(loaded, form, "{what} reads back");
            assert!(press.forms_in(Os::Linux, false).contains(&loaded), "{what}");
        }
        // Where text goes, Ctrl+KeyA's binding still matches and plain KeyJ's does not.
        assert!(
            russian_ctrl_a
                .forms_in(Os::Linux, true)
                .contains(&fixture_form("ctrl+a"))
        );
        assert!(
            !russian_j
                .forms_in(Os::Linux, true)
                .contains(&fixture_form("j"))
        );
    }
}
