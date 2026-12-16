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

    /// The press the shortcut recorder writes: the typed form when it loads back as itself, or a
    /// lone modifier, which the recorder shows while the rest of the press is held.
    pub fn recorded(&self) -> Option<KeyMapPress> {
        self.recorded_on(Os::CURRENT)
    }

    pub(super) fn recorded_on(&self, os: Os) -> Option<KeyMapPress> {
        self.typed_and_base(os)
            .0
            .filter(|press| press.reads_back() || press.is_modifiers())
    }

    /// Every press a binding can match this one by, in order: the typed form, then the base form
    /// when it differs.
    pub fn forms(&self) -> Vec<KeyMapPress> {
        self.forms_on(Os::CURRENT)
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
                repeat: false,
            },
            mods,
        }
    }

    fn chr(c: &str) -> Key {
        Key::Character(c.into())
    }

    /// Each binding's press; `[Backquote]`, which no binding names yet, is the physical key.
    fn bindings(written: &[&str]) -> Vec<KeyMapPress> {
        written
            .iter()
            .map(|w| match w.strip_suffix("[Backquote]") {
                Some(mods) => KeyMapPress {
                    key: KeyMapKey::Physical(Code::Backquote),
                    ..KeyMapPress::parse(&format!("{mods}a")).unwrap().remove(0)
                },
                None => KeyMapPress::parse(w).unwrap().remove(0),
            })
            .collect()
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
                "German dead Backquote",
                press(
                    Code::Backquote,
                    Key::Named(NamedKey::Dead),
                    unidentified,
                    Modifiers::empty(),
                ),
                None,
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
            assert_eq!(press.recorded_on(Os::Linux), recorded, "{what}");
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

    /// The probe's rows: layout, case, and the press winit reported.
    fn probed() -> Vec<(&'static str, &'static str, KeyPress, Vec<&'static str>)> {
        include_str!("testdata/probe_presses.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                let press = press(
                    f[2].parse().unwrap(),
                    probe_key(f[3]),
                    probe_key(f[4]),
                    fixture_mods(f[5]),
                );
                (f[0], f[1], press, f[6..].to_vec())
            })
            .collect()
    }

    #[test]
    fn every_probed_press_has_the_forms_its_row_lists() {
        let rows = probed();
        let mut layouts: Vec<_> = rows.iter().map(|row| row.0).collect();
        layouts.dedup();
        assert_eq!(layouts, ["de", "es", "fr", "us"]);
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
        for (layout, case, press, _) in &rows {
            let table = match *layout {
                "us" => &vscode["linux_en_us"],
                "de" => &german,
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
            // VS Code's en_us table has a third level on IntlBackslash that xkb's us lacks.
            if *layout == "us"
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
    fn rule(
        os: Os,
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
        } else if os == Os::MacOs
            && mods.contains(Modifiers::ALT | Modifiers::SHIFT)
            && (vscode_only
                .is_some_and(|c| c.iter().any(|c| c.mods.contains(Modifiers::ALT)))
                || lapce_only.is_some_and(|form| Some(form) == base.as_ref()))
        {
            // VS Code binds Option+Shift on a key by the character Shift types on it, where
            // Lapce has the Option character and the key's own.
            "option-shift"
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

    /// Every difference between Lapce's forms and VS Code's combinations on its recorded
    /// layouts, one line each: layout, press, side, binding, rule.
    fn vscode_differences() -> String {
        let keys = vscode_keys();
        let mut out = String::from(
            "# Where Lapce's forms and VS Code's KeyCode combinations differ on the layouts in\n\
             # vscode_keys.tsv (MIT, see vscode-LICENSE.txt). Columns: layout, press, the side with\n\
             # the extra binding, the binding, and the rule that makes it.\n",
        );
        for line in include_str!("testdata/vscode_combinations.tsv").lines() {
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
            let forms = press.forms_on(os);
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
            let (typed, _) = press.typed_and_base(os);
            for form in &forms {
                if vscode.contains(form) {
                    continue;
                }
                if Some(form) == typed.as_ref() && unnameable(os, &press, form) {
                    continue;
                }
                let why =
                    rule(os, code, &press, combinations, None, Some(form), &vscode);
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

    /// The differences from VS Code, each with its rule, in `vscode_differences.tsv`. Set
    /// `LAPCE_RECORD_VSCODE_DIFFERENCES=1` to write them again.
    #[test]
    fn lapce_differs_from_vscode_only_where_a_rule_says() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/keypress/testdata/vscode_differences.tsv"
        );
        let got = vscode_differences();
        if std::env::var_os("LAPCE_RECORD_VSCODE_DIFFERENCES").is_some() {
            std::fs::write(path, &got).unwrap();
        }
        let unexplained: Vec<_> =
            got.lines().filter(|l| l.ends_with("UNEXPLAINED")).collect();
        assert!(unexplained.is_empty(), "{unexplained:#?}");
        assert_eq!(got, std::fs::read_to_string(path).unwrap());
    }
}
