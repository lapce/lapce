use std::{fmt::Display, str::FromStr};

use floem::ui_events::{
    keyboard::{Code, Key, Modifiers, NamedKey},
    pointer::PointerButton,
};
use itertools::Itertools;
use lapce_core::mode::Modes;

#[derive(PartialEq, Debug, Clone)]
pub enum KeymapMatch {
    Full(String),
    Multiple(Vec<String>),
    Prefix,
    None,
}

/// Single keybinding entry in settings
#[derive(PartialEq, Eq, Hash, Clone, Debug)]
pub struct KeyMap {
    pub key: Vec<KeyMapPress>,
    pub modes: Modes,
    pub when: Option<String>,
    pub command: String,
}

impl KeyMap {
    /// The binding's keys as keymaps.toml writes them.
    pub fn text(&self) -> String {
        self.key.iter().join(" ")
    }

    /// Whether `query` appears, ignoring case, in this binding's keys as labelled on `os`, in
    /// their text, in their text with Meta spelled for `os`, or in VS Code's settings form
    /// of them.
    pub fn keys_match_on(&self, query: &str, os: Os) -> bool {
        let query = query.to_lowercase();
        let label = self.key.iter().map(|k| k.label_on(os)).join(" ");
        let os_text = self.key.iter().map(|k| k.text_on(os)).join(" ");
        let settings_form =
            self.key.iter().map(|k| k.settings_form_on(os)).join(" ");
        [label, self.text(), os_text, settings_form]
            .iter()
            .any(|keys| keys.to_lowercase().contains(&query))
    }
}

#[derive(PartialEq, Eq, Hash, Clone, Debug)]
pub enum KeyMapKey {
    Pointer(PointerButton),
    Logical(Key),
    Physical(Code),
}

#[derive(PartialEq, Eq, Hash, Clone, Debug)]
pub struct KeyMapPress {
    pub key: KeyMapKey,
    pub mods: Modifiers,
}

impl KeyMapPress {
    pub fn is_char(&self) -> bool {
        let mut mods = self.mods;
        mods.set(Modifiers::SHIFT, false);
        if mods.is_empty() {
            if let KeyMapKey::Logical(Key::Character(_)) = &self.key {
                return true;
            }
        }
        false
    }

    pub fn is_modifiers(&self) -> bool {
        if let KeyMapKey::Physical(physical) = &self.key {
            matches!(
                physical,
                Code::MetaLeft
                    | Code::MetaRight
                    | Code::ShiftLeft
                    | Code::ShiftRight
                    | Code::ControlLeft
                    | Code::ControlRight
                    | Code::AltLeft
                    | Code::AltRight
            )
        } else if let KeyMapKey::Logical(Key::Named(key)) = &self.key {
            matches!(
                key,
                NamedKey::Meta
                    | NamedKey::Shift
                    | NamedKey::Control
                    | NamedKey::Alt
                    | NamedKey::AltGraph
            )
        } else {
            false
        }
    }

    /// How the keymap settings and the palette show this press on the running OS.
    pub fn label(&self) -> String {
        self.label_on(Os::CURRENT)
    }

    /// How the keymap settings and the palette show this press on `os`: as VS Code labels it on
    /// a US keyboard. Unlike the binding's text, a label need not load back.
    pub fn label_on(&self, os: Os) -> String {
        let (names, separator) = match os {
            Os::MacOs => (["⌃", "⇧", "⌥", "⌘"], ""),
            Os::Windows => (["Ctrl", "Shift", "Alt", "Windows"], "+"),
            Os::Linux => (["Ctrl", "Shift", "Alt", "Super"], "+"),
        };
        let key = self.key.label_on(os);
        let mods = self.mods | self.key.own_modifier();
        let mut parts = Self::modifier_names(mods, names);
        if !key.is_empty() {
            parts.push(key);
        }
        parts.join(separator)
    }

    /// This press's text with Meta spelled as `os` names it: `Cmd+Shift+p` on macOS.
    fn text_on(&self, os: Os) -> String {
        let text = self.to_string();
        let meta = match os {
            Os::MacOs => "Cmd+",
            Os::Windows => "Win+",
            Os::Linux => return text,
        };
        if self.mods.contains(Modifiers::META) {
            text.replacen("Meta+", meta, 1)
        } else {
            text
        }
    }

    /// VS Code's settings form of this press on `os`, as its keybindings.json writes it on a
    /// US keyboard.
    fn settings_form_on(&self, os: Os) -> String {
        let meta = match os {
            Os::MacOs => "cmd",
            Os::Windows => "win",
            Os::Linux => "meta",
        };
        let mods = self.mods | self.key.own_modifier();
        let mut parts = Self::modifier_names(mods, ["ctrl", "shift", "alt", meta]);
        let key = self.key.settings_name();
        if !key.is_empty() {
            parts.push(key);
        }
        parts.join("+")
    }

    /// `names` of the modifiers in `mods`, in VS Code's order: Ctrl, Shift, Alt, Meta.
    fn modifier_names(mods: Modifiers, names: [&str; 4]) -> Vec<String> {
        [
            Modifiers::CONTROL,
            Modifiers::SHIFT,
            Modifiers::ALT,
            Modifiers::META,
        ]
        .into_iter()
        .zip(names)
        .filter(|(modifier, _)| mods.contains(*modifier))
        .map(|(_, name)| name.to_string())
        .collect()
    }

    /// Whether this press, written as a binding, loads back as itself.
    pub fn reads_back(&self) -> bool {
        Self::parse(&self.to_string()).ok().as_deref()
            == Some(std::slice::from_ref(self))
    }

    /// The presses of a binding's key, or why the binding cannot load.
    pub fn parse(key: &str) -> anyhow::Result<Vec<Self>> {
        let presses = key
            .split(' ')
            .filter(|k| !k.is_empty())
            .map(|k| {
                let (modifiers, name) = if k == "+" {
                    ("", "+")
                } else if let Some(remaining) = k.strip_suffix("++") {
                    (remaining, "+")
                } else {
                    match k.rsplit_once('+') {
                        Some(pair) => pair,
                        None => ("", k),
                    }
                };

                let mut mods = Modifiers::empty();
                for part in modifiers.to_lowercase().split('+') {
                    match part {
                        "ctrl" | "control" => mods.set(Modifiers::CONTROL, true),
                        "meta" | "cmd" | "command" | "super" | "win" => {
                            mods.set(Modifiers::META, true)
                        }
                        "shift" => mods.set(Modifiers::SHIFT, true),
                        "alt" | "option" => mods.set(Modifiers::ALT, true),
                        "" => (),
                        other => {
                            anyhow::bail!("unknown modifier `{other}` in `{k}`")
                        }
                    }
                }

                let key = name
                    .parse()
                    .map_err(|err| anyhow::anyhow!("`{k}`: {err}"))?;
                Ok(KeyMapPress { key, mods })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if presses.is_empty() {
            anyhow::bail!("no key");
        }
        Ok(presses)
    }
}

/// The OS whose rules a press or a label follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Os {
    Linux,
    MacOs,
    Windows,
}

impl Os {
    pub const CURRENT: Os = if cfg!(target_os = "macos") {
        Os::MacOs
    } else if cfg!(target_os = "windows") {
        Os::Windows
    } else {
        Os::Linux
    };
}

impl KeyMapKey {
    /// The modifier this key is, if it is one.
    fn own_modifier(&self) -> Modifiers {
        match self {
            Self::Logical(Key::Named(NamedKey::Control)) => Modifiers::CONTROL,
            Self::Logical(Key::Named(NamedKey::Shift)) => Modifiers::SHIFT,
            Self::Logical(Key::Named(NamedKey::Alt)) => Modifiers::ALT,
            Self::Logical(Key::Named(NamedKey::Meta)) => Modifiers::META,
            _ => Modifiers::empty(),
        }
    }

    /// The key's part of VS Code's settings form of a press, empty for a modifier key. Names
    /// follow VS Code's key table (keyCodes.ts); a key VS Code has no name for keeps its own.
    fn settings_name(&self) -> String {
        if !self.own_modifier().is_empty() {
            return String::new();
        }
        let name = match self {
            Self::Logical(Key::Named(NamedKey::ArrowLeft)) => "left",
            Self::Logical(Key::Named(NamedKey::ArrowUp)) => "up",
            Self::Logical(Key::Named(NamedKey::ArrowRight)) => "right",
            Self::Logical(Key::Named(NamedKey::ArrowDown)) => "down",
            Self::Logical(Key::Named(NamedKey::Pause)) => "pausebreak",
            Self::Logical(Key::Named(NamedKey::MediaPlayPause)) => "mediaplaypause",
            _ => return self.to_string().to_lowercase(),
        };
        name.to_string()
    }

    /// The key's part of a press's label on `os`, empty for a modifier key, which shows as
    /// its modifier. Names follow VS Code's key table (keyCodes.ts); a key VS Code has no
    /// name for keeps its own.
    fn label_on(&self, os: Os) -> String {
        let Self::Logical(key) = self else {
            return self.to_string();
        };
        let named = match key {
            Key::Character(text) => {
                let mut chars = text.chars();
                let upper = match (chars.next(), chars.next()) {
                    (Some(c), None) if c.is_alphabetic() => {
                        let mut upper = c.to_uppercase();
                        upper.next().filter(|_| upper.next().is_none())
                    }
                    _ => None,
                };
                return upper.map_or_else(|| self.to_string(), String::from);
            }
            Key::Named(named) => named,
        };
        if !self.own_modifier().is_empty() {
            return String::new();
        }
        let name = match (os, named) {
            (Os::MacOs, NamedKey::ArrowLeft) => "←",
            (Os::MacOs, NamedKey::ArrowUp) => "↑",
            (Os::MacOs, NamedKey::ArrowRight) => "→",
            (Os::MacOs, NamedKey::ArrowDown) => "↓",
            (_, NamedKey::ArrowLeft) => "LeftArrow",
            (_, NamedKey::ArrowUp) => "UpArrow",
            (_, NamedKey::ArrowRight) => "RightArrow",
            (_, NamedKey::ArrowDown) => "DownArrow",
            (_, NamedKey::Delete) => "Del",
            (_, NamedKey::Pause) => "PauseBreak",
            (_, NamedKey::MediaPlayPause) => "MediaPlayPause",
            _ => return self.to_string(),
        };
        name.to_string()
    }
}

impl FromStr for KeyMapKey {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        use floem::ui_events::pointer::PointerButton;
        let pointer = match s.to_lowercase().as_str() {
            "mousemiddle" => Some(PointerButton::Auxiliary),
            "mouseforward" => Some(PointerButton::X2),
            "mousebackward" => Some(PointerButton::X1),
            _ => None,
        };
        let key = if let Some(button) = pointer {
            KeyMapKey::Pointer(button)
        } else if let Some(name) =
            s.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
        {
            let code = match name.to_lowercase().as_str() {
                "esc" => Code::Escape,
                "bs" => Code::Backspace,
                "up" => Code::ArrowUp,
                "down" => Code::ArrowDown,
                "left" => Code::ArrowLeft,
                "right" => Code::ArrowRight,
                "del" => Code::Delete,
                "alt" => Code::AltLeft,
                "altgraph" => Code::AltRight,
                "control" => Code::ControlLeft,
                "meta" => Code::MetaLeft,
                "shift" => Code::ShiftLeft,
                "super" => Code::MetaLeft,
                "play" => Code::MediaPlayPause,
                _ => CODE_NAMES
                    .iter()
                    .find(|code| code.eq_ignore_ascii_case(name))
                    .and_then(|code| code.parse().ok())
                    .ok_or_else(|| {
                        anyhow::anyhow!("unrecognized physical key code {name}")
                    })?,
            };
            KeyMapKey::Physical(code)
        } else {
            let key = match s.to_lowercase().as_str() {
                "esc" => Key::Named(NamedKey::Escape),
                "space" => Key::Character(" ".into()),
                "bs" => Key::Named(NamedKey::Backspace),
                "up" => Key::Named(NamedKey::ArrowUp),
                "down" => Key::Named(NamedKey::ArrowDown),
                "left" => Key::Named(NamedKey::ArrowLeft),
                "right" => Key::Named(NamedKey::ArrowRight),
                "del" => Key::Named(NamedKey::Delete),
                "alt" => Key::Named(NamedKey::Alt),
                "altgraph" => Key::Named(NamedKey::AltGraph),
                "capslock" => Key::Named(NamedKey::CapsLock),
                "control" => Key::Named(NamedKey::Control),
                "fn" => Key::Named(NamedKey::Fn),
                "fnlock" => Key::Named(NamedKey::FnLock),
                "meta" => Key::Named(NamedKey::Meta),
                "numlock" => Key::Named(NamedKey::NumLock),
                "scrolllock" => Key::Named(NamedKey::ScrollLock),
                "shift" => Key::Named(NamedKey::Shift),
                // xkb still reports Hyper_L and Hyper_R as this legacy key.
                #[allow(deprecated)]
                "hyper" => Key::Named(NamedKey::Hyper),
                "super" => Key::Named(NamedKey::Meta),
                "enter" => Key::Named(NamedKey::Enter),
                "tab" => Key::Named(NamedKey::Tab),
                "arrowdown" => Key::Named(NamedKey::ArrowDown),
                "arrowleft" => Key::Named(NamedKey::ArrowLeft),
                "arrowright" => Key::Named(NamedKey::ArrowRight),
                "arrowup" => Key::Named(NamedKey::ArrowUp),
                "end" => Key::Named(NamedKey::End),
                "home" => Key::Named(NamedKey::Home),
                "pagedown" => Key::Named(NamedKey::PageDown),
                "pageup" => Key::Named(NamedKey::PageUp),
                "backspace" => Key::Named(NamedKey::Backspace),
                "copy" => Key::Named(NamedKey::Copy),
                "cut" => Key::Named(NamedKey::Cut),
                "delete" => Key::Named(NamedKey::Delete),
                "insert" => Key::Named(NamedKey::Insert),
                "paste" => Key::Named(NamedKey::Paste),
                "undo" => Key::Named(NamedKey::Undo),
                "again" => Key::Named(NamedKey::Again),
                "contextmenu" => Key::Named(NamedKey::ContextMenu),
                "escape" => Key::Named(NamedKey::Escape),
                "find" => Key::Named(NamedKey::Find),
                "help" => Key::Named(NamedKey::Help),
                "pause" => Key::Named(NamedKey::Pause),
                "play" => Key::Named(NamedKey::MediaPlayPause),
                "props" => Key::Named(NamedKey::Props),
                "select" => Key::Named(NamedKey::Select),
                "eject" => Key::Named(NamedKey::Eject),
                "power" => Key::Named(NamedKey::Power),
                "printscreen" => Key::Named(NamedKey::PrintScreen),
                "wakeup" => Key::Named(NamedKey::WakeUp),
                "convert" => Key::Named(NamedKey::Convert),
                "nonconvert" => Key::Named(NamedKey::NonConvert),
                "hiragana" => Key::Named(NamedKey::Hiragana),
                "katakana" => Key::Named(NamedKey::Katakana),
                "f1" => Key::Named(NamedKey::F1),
                "f2" => Key::Named(NamedKey::F2),
                "f3" => Key::Named(NamedKey::F3),
                "f4" => Key::Named(NamedKey::F4),
                "f5" => Key::Named(NamedKey::F5),
                "f6" => Key::Named(NamedKey::F6),
                "f7" => Key::Named(NamedKey::F7),
                "f8" => Key::Named(NamedKey::F8),
                "f9" => Key::Named(NamedKey::F9),
                "f10" => Key::Named(NamedKey::F10),
                "f11" => Key::Named(NamedKey::F11),
                "f12" => Key::Named(NamedKey::F12),
                "mediastop" => Key::Named(NamedKey::MediaStop),
                "open" => Key::Named(NamedKey::Open),
                name if name.chars().count() == 1 => Key::Character(name.into()),
                _ => anyhow::bail!("unknown key `{s}`"),
            };
            KeyMapKey::Logical(key)
        };
        Ok(key)
    }
}

/// Every name keyboard-types' `Code` parses, matched without case in `[Code]`. Unidentified is
/// left out: no binding can name a key the platform did not identify.
const CODE_NAMES: [&str; 221] = [
    "Backquote",
    "Backslash",
    "BracketLeft",
    "BracketRight",
    "Comma",
    "Digit0",
    "Digit1",
    "Digit2",
    "Digit3",
    "Digit4",
    "Digit5",
    "Digit6",
    "Digit7",
    "Digit8",
    "Digit9",
    "Equal",
    "IntlBackslash",
    "IntlRo",
    "IntlYen",
    "KeyA",
    "KeyB",
    "KeyC",
    "KeyD",
    "KeyE",
    "KeyF",
    "KeyG",
    "KeyH",
    "KeyI",
    "KeyJ",
    "KeyK",
    "KeyL",
    "KeyM",
    "KeyN",
    "KeyO",
    "KeyP",
    "KeyQ",
    "KeyR",
    "KeyS",
    "KeyT",
    "KeyU",
    "KeyV",
    "KeyW",
    "KeyX",
    "KeyY",
    "KeyZ",
    "Minus",
    "Period",
    "Quote",
    "Semicolon",
    "Slash",
    "AltLeft",
    "AltRight",
    "Backspace",
    "CapsLock",
    "ContextMenu",
    "ControlLeft",
    "ControlRight",
    "Enter",
    "MetaLeft",
    "OSLeft",
    "MetaRight",
    "OSRight",
    "ShiftLeft",
    "ShiftRight",
    "Space",
    "Tab",
    "Convert",
    "KanaMode",
    "Lang1",
    "Lang2",
    "Lang3",
    "Lang4",
    "Lang5",
    "NonConvert",
    "Delete",
    "End",
    "Help",
    "Home",
    "Insert",
    "PageDown",
    "PageUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "ArrowUp",
    "NumLock",
    "Numpad0",
    "Numpad1",
    "Numpad2",
    "Numpad3",
    "Numpad4",
    "Numpad5",
    "Numpad6",
    "Numpad7",
    "Numpad8",
    "Numpad9",
    "NumpadAdd",
    "NumpadBackspace",
    "NumpadClear",
    "NumpadClearEntry",
    "NumpadComma",
    "NumpadDecimal",
    "NumpadDivide",
    "NumpadEnter",
    "NumpadEqual",
    "NumpadHash",
    "NumpadMemoryAdd",
    "NumpadMemoryClear",
    "NumpadMemoryRecall",
    "NumpadMemoryStore",
    "NumpadMemorySubtract",
    "NumpadMultiply",
    "NumpadParenLeft",
    "NumpadParenRight",
    "NumpadStar",
    "NumpadSubtract",
    "Escape",
    "Fn",
    "FnLock",
    "PrintScreen",
    "ScrollLock",
    "Pause",
    "BrowserBack",
    "BrowserFavorites",
    "BrowserForward",
    "BrowserHome",
    "BrowserRefresh",
    "BrowserSearch",
    "BrowserStop",
    "Eject",
    "LaunchApp1",
    "LaunchApp2",
    "LaunchMail",
    "MediaPlayPause",
    "MediaSelect",
    "LaunchMediaPlayer",
    "MediaStop",
    "MediaTrackNext",
    "MediaTrackPrevious",
    "Power",
    "Sleep",
    "AudioVolumeDown",
    "VolumeDown",
    "AudioVolumeMute",
    "VolumeMute",
    "AudioVolumeUp",
    "VolumeUp",
    "WakeUp",
    "Hyper",
    "Super",
    "Turbo",
    "Abort",
    "Resume",
    "Suspend",
    "Again",
    "Copy",
    "Cut",
    "Find",
    "Open",
    "Paste",
    "Props",
    "Select",
    "Undo",
    "Hiragana",
    "Katakana",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "F13",
    "F14",
    "F15",
    "F16",
    "F17",
    "F18",
    "F19",
    "F20",
    "F21",
    "F22",
    "F23",
    "F24",
    "F25",
    "F26",
    "F27",
    "F28",
    "F29",
    "F30",
    "F31",
    "F32",
    "F33",
    "F34",
    "F35",
    "BrightnessDown",
    "BrightnessUp",
    "DisplayToggleIntExt",
    "KeyboardLayoutSelect",
    "LaunchAssistant",
    "LaunchControlPanel",
    "LaunchScreenSaver",
    "MailForward",
    "MailReply",
    "MailSend",
    "MediaFastForward",
    "MediaPause",
    "MediaPlay",
    "MediaRecord",
    "MediaRewind",
    "MicrophoneMuteToggle",
    "PrivacyScreenToggle",
    "KeyboardBacklightToggle",
    "SelectTask",
    "ShowAllWindows",
    "ZoomToggle",
];

impl Display for KeyMapPress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.mods.contains(Modifiers::CONTROL) {
            if let Err(err) = f.write_str("Ctrl+") {
                tracing::error!("{:?}", err);
            }
        }
        if self.mods.contains(Modifiers::ALT) {
            if let Err(err) = f.write_str("Alt+") {
                tracing::error!("{:?}", err);
            }
        }
        if self.mods.contains(Modifiers::META) {
            if let Err(err) = f.write_str("Meta+") {
                tracing::error!("{:?}", err);
            }
        }
        if self.mods.contains(Modifiers::SHIFT) {
            if let Err(err) = f.write_str("Shift+") {
                tracing::error!("{:?}", err);
            }
        }
        f.write_str(&self.key.to_string())
    }
}

impl Display for KeyMapKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use floem::ui_events::pointer::PointerButton as B;

        match self {
            Self::Physical(physical) => write!(f, "[{physical}]"),
            Self::Logical(key) => match key {
                Key::Named(key) => match key {
                    NamedKey::Backspace => f.write_str("Backspace"),
                    NamedKey::CapsLock => f.write_str("CapsLock"),
                    NamedKey::Enter => f.write_str("Enter"),
                    NamedKey::Delete => f.write_str("Delete"),
                    NamedKey::End => f.write_str("End"),
                    NamedKey::Home => f.write_str("Home"),
                    NamedKey::PageDown => f.write_str("PageDown"),
                    NamedKey::PageUp => f.write_str("PageUp"),
                    NamedKey::ArrowDown => f.write_str("ArrowDown"),
                    NamedKey::ArrowUp => f.write_str("ArrowUp"),
                    NamedKey::ArrowLeft => f.write_str("ArrowLeft"),
                    NamedKey::ArrowRight => f.write_str("ArrowRight"),
                    NamedKey::Escape => f.write_str("Escape"),
                    NamedKey::Fn => f.write_str("Fn"),
                    NamedKey::Shift => f.write_str("Shift"),
                    NamedKey::Meta => f.write_str("Meta"),
                    NamedKey::Control => f.write_str("Control"),
                    NamedKey::Alt => f.write_str("Alt"),
                    NamedKey::AltGraph => f.write_str("AltGraph"),
                    NamedKey::Tab => f.write_str("Tab"),
                    NamedKey::F1 => f.write_str("F1"),
                    NamedKey::F2 => f.write_str("F2"),
                    NamedKey::F3 => f.write_str("F3"),
                    NamedKey::F4 => f.write_str("F4"),
                    NamedKey::F5 => f.write_str("F5"),
                    NamedKey::F6 => f.write_str("F6"),
                    NamedKey::F7 => f.write_str("F7"),
                    NamedKey::F8 => f.write_str("F8"),
                    NamedKey::F9 => f.write_str("F9"),
                    NamedKey::F10 => f.write_str("F10"),
                    NamedKey::F11 => f.write_str("F11"),
                    NamedKey::F12 => f.write_str("F12"),
                    NamedKey::FnLock => f.write_str("FnLock"),
                    NamedKey::NumLock => f.write_str("NumLock"),
                    NamedKey::ScrollLock => f.write_str("ScrollLock"),
                    NamedKey::Insert => f.write_str("Insert"),
                    NamedKey::Copy => f.write_str("Copy"),
                    NamedKey::Cut => f.write_str("Cut"),
                    NamedKey::Paste => f.write_str("Paste"),
                    NamedKey::Undo => f.write_str("Undo"),
                    NamedKey::Again => f.write_str("Again"),
                    NamedKey::ContextMenu => f.write_str("ContextMenu"),
                    NamedKey::Find => f.write_str("Find"),
                    NamedKey::Help => f.write_str("Help"),
                    NamedKey::Pause => f.write_str("Pause"),
                    NamedKey::MediaPlayPause => f.write_str("Play"),
                    NamedKey::Props => f.write_str("Props"),
                    NamedKey::Select => f.write_str("Select"),
                    NamedKey::Eject => f.write_str("Eject"),
                    NamedKey::Power => f.write_str("Power"),
                    NamedKey::PrintScreen => f.write_str("PrintScreen"),
                    NamedKey::WakeUp => f.write_str("WakeUp"),
                    NamedKey::Convert => f.write_str("Convert"),
                    NamedKey::NonConvert => f.write_str("NonConvert"),
                    NamedKey::Hiragana => f.write_str("Hiragana"),
                    NamedKey::Katakana => f.write_str("Katakana"),
                    NamedKey::MediaStop => f.write_str("MediaStop"),
                    NamedKey::Open => f.write_str("Open"),
                    NamedKey::Dead => f.write_str("dead"),
                    _ => f.write_str("Unidentified"),
                },
                Key::Character(s) if s == " " => f.write_str("Space"),
                Key::Character(s) => f.write_str(s),
            },
            Self::Pointer(B::Auxiliary) => f.write_str("MouseMiddle"),
            Self::Pointer(B::X2) => f.write_str("MouseForward"),
            Self::Pointer(B::X1) => f.write_str("MouseBackward"),
            Self::Pointer(_) => f.write_str("MouseUnimplemented"),
        }
    }
}

#[cfg(test)]
mod tests {
    use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use itertools::Itertools;
    use lapce_core::mode::Modes;

    use super::{CODE_NAMES, KeyMap, KeyMapKey, KeyMapPress, Os};

    fn press(key: KeyMapKey) -> KeyMapPress {
        KeyMapPress {
            key,
            mods: Modifiers::empty(),
        }
    }

    #[test]
    fn meta_keys_are_modifiers() {
        for key in [
            KeyMapKey::Physical(Code::MetaLeft),
            KeyMapKey::Physical(Code::MetaRight),
            KeyMapKey::Logical(Key::Named(NamedKey::Meta)),
        ] {
            assert!(press(key.clone()).is_modifiers(), "{key:?}");
        }
        assert!(
            !press(KeyMapKey::Logical(Key::Character("a".into()))).is_modifiers()
        );
    }

    #[test]
    fn meta_and_super_name_the_meta_key() {
        for name in ["meta", "super"] {
            assert_eq!(
                name.parse::<KeyMapKey>().unwrap(),
                KeyMapKey::Logical(Key::Named(NamedKey::Meta)),
                "{name}"
            );
        }
    }

    #[test]
    fn meta_keys_display_as_meta() {
        for (key, shown) in [
            (KeyMapKey::Physical(Code::MetaLeft), "[MetaLeft]"),
            (KeyMapKey::Physical(Code::MetaRight), "[MetaRight]"),
            (KeyMapKey::Logical(Key::Named(NamedKey::Meta)), "Meta"),
        ] {
            assert_eq!(key.to_string(), shown, "{key:?}");
        }
    }

    #[test]
    fn a_bracketed_name_is_its_physical_key() {
        let wrong = [
            ("esc", Code::Escape),
            ("space", Code::Space),
            ("bs", Code::Backspace),
            ("up", Code::ArrowUp),
            ("down", Code::ArrowDown),
            ("left", Code::ArrowLeft),
            ("right", Code::ArrowRight),
            ("del", Code::Delete),
            ("alt", Code::AltLeft),
            ("altgraph", Code::AltRight),
            ("capslock", Code::CapsLock),
            ("control", Code::ControlLeft),
            ("fn", Code::Fn),
            ("fnlock", Code::FnLock),
            ("meta", Code::MetaLeft),
            ("numlock", Code::NumLock),
            ("scrolllock", Code::ScrollLock),
            ("shift", Code::ShiftLeft),
            ("super", Code::MetaLeft),
            ("enter", Code::Enter),
            ("tab", Code::Tab),
            ("arrowdown", Code::ArrowDown),
            ("arrowleft", Code::ArrowLeft),
            ("arrowright", Code::ArrowRight),
            ("arrowup", Code::ArrowUp),
            ("end", Code::End),
            ("home", Code::Home),
            ("pagedown", Code::PageDown),
            ("pageup", Code::PageUp),
            ("backspace", Code::Backspace),
            ("copy", Code::Copy),
            ("cut", Code::Cut),
            ("delete", Code::Delete),
            ("insert", Code::Insert),
            ("paste", Code::Paste),
            ("undo", Code::Undo),
            ("again", Code::Again),
            ("contextmenu", Code::ContextMenu),
            ("escape", Code::Escape),
            ("find", Code::Find),
            ("help", Code::Help),
            ("pause", Code::Pause),
            ("play", Code::MediaPlayPause),
            ("props", Code::Props),
            ("select", Code::Select),
            ("eject", Code::Eject),
            ("power", Code::Power),
            ("printscreen", Code::PrintScreen),
            ("wakeup", Code::WakeUp),
            ("convert", Code::Convert),
            ("nonconvert", Code::NonConvert),
            ("hiragana", Code::Hiragana),
            ("katakana", Code::Katakana),
            ("f1", Code::F1),
            ("f2", Code::F2),
            ("f3", Code::F3),
            ("f4", Code::F4),
            ("f5", Code::F5),
            ("f6", Code::F6),
            ("f7", Code::F7),
            ("f8", Code::F8),
            ("f9", Code::F9),
            ("f10", Code::F10),
            ("f11", Code::F11),
            ("f12", Code::F12),
            ("mediastop", Code::MediaStop),
            ("open", Code::Open),
        ]
        .into_iter()
        .filter_map(|(name, code)| {
            let bracketed = format!("[{name}]");
            let parsed = bracketed.parse::<KeyMapKey>().ok();
            (parsed != Some(KeyMapKey::Physical(code)))
                .then(|| format!("{bracketed} gave {parsed:?}"))
        })
        .collect::<Vec<_>>();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn every_code_name_loads_in_any_case_and_its_text_loads_back() {
        let mut wrong = Vec::new();
        // `[super]` keeps naming the left Meta key, as it did before code names; no platform
        // reports Code::Super.
        for name in CODE_NAMES.iter().filter(|name| **name != "Super") {
            let code: Code = name.parse().unwrap();
            for written in
                [name.to_string(), name.to_lowercase(), name.to_uppercase()]
            {
                let parsed = format!("[{written}]").parse::<KeyMapKey>().ok();
                if parsed != Some(KeyMapKey::Physical(code)) {
                    wrong.push(format!("[{written}] gave {parsed:?}"));
                }
            }
            let press = KeyMapPress {
                key: KeyMapKey::Physical(code),
                mods: Modifiers::CONTROL | Modifiers::SHIFT,
            };
            if !press.reads_back() {
                wrong.push(format!("{name}: text {press}"));
            }
            if !CODE_NAMES.contains(&code.to_string().as_str()) {
                wrong
                    .push(format!("{name} is shown as {code}, which is not listed"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert!("[Unidentified]".parse::<KeyMapKey>().is_err());
        for super_name in ["[Super]", "[super]", "[SUPER]"] {
            assert_eq!(
                super_name.parse::<KeyMapKey>().unwrap(),
                KeyMapKey::Physical(Code::MetaLeft),
                "{super_name}"
            );
        }
    }

    #[test]
    fn brackets_as_keys_and_unbracketed_names_parse_as_logical_keys() {
        let char_key = |c: &str| KeyMapKey::Logical(Key::Character(c.into()));
        assert_eq!(
            KeyMapPress::parse("alt+[").unwrap(),
            vec![KeyMapPress {
                key: char_key("["),
                mods: Modifiers::ALT,
            }]
        );
        assert_eq!(
            KeyMapPress::parse("[ (").unwrap(),
            vec![press(char_key("[")), press(char_key("("))]
        );
        assert_eq!(KeyMapPress::parse("a").unwrap(), vec![press(char_key("a"))]);
        assert_eq!(
            KeyMapPress::parse("esc").unwrap(),
            vec![press(KeyMapKey::Logical(Key::Named(NamedKey::Escape)))]
        );
    }

    #[test]
    fn an_unknown_or_empty_bracketed_name_is_an_error() {
        for s in ["[nosuchkey]", "[]"] {
            assert!(s.parse::<KeyMapKey>().is_err(), "{s}");
        }
    }

    #[test]
    fn a_key_loads_as_written() {
        let char_key = |c: &str| KeyMapKey::Logical(Key::Character(c.into()));
        let ctrl_shift = Modifiers::CONTROL.union(Modifiers::SHIFT);
        for (written, key, mods) in [
            ("$", "$", Modifiers::empty()),
            ("shift+4", "4", Modifiers::SHIFT),
            ("ctrl+/", "/", Modifiers::CONTROL),
            ("ctrl+shift+7", "7", ctrl_shift),
            ("shift+$", "$", Modifiers::SHIFT),
            ("ctrl+shift+P", "p", ctrl_shift),
            ("shift+ç", "ç", Modifiers::SHIFT),
        ] {
            assert_eq!(
                KeyMapPress::parse(written).ok(),
                Some(vec![KeyMapPress {
                    key: char_key(key),
                    mods,
                }]),
                "{written}"
            );
        }
        assert_eq!(
            KeyMapPress::parse("shift+tab").unwrap(),
            vec![KeyMapPress {
                key: KeyMapKey::Logical(Key::Named(NamedKey::Tab)),
                mods: Modifiers::SHIFT,
            }]
        );
    }

    #[test]
    fn every_modifier_name_loads_and_altgr_does_not() {
        for (names, mods) in [
            (&["ctrl", "control", "Ctrl"][..], Modifiers::CONTROL),
            (&["shift", "Shift"][..], Modifiers::SHIFT),
            (&["alt", "option", "Alt"][..], Modifiers::ALT),
            (
                &["meta", "cmd", "command", "super", "win", "Cmd", "Win"][..],
                Modifiers::META,
            ),
        ] {
            for name in names {
                assert_eq!(
                    KeyMapPress::parse(&format!("{name}+a")).ok(),
                    Some(vec![KeyMapPress {
                        key: KeyMapKey::Logical(Key::Character("a".into())),
                        mods,
                    }]),
                    "{name}"
                );
            }
        }
        assert!(KeyMapPress::parse("altgr+a").is_err());
    }

    #[test]
    fn an_unknown_word_or_modifier_is_an_error() {
        for written in [
            "foo",
            "ctrl+foo",
            "g gg",
            "hyperx+a",
            "altgr+q",
            "ctrl+k [nosuchkey]",
            "MouseUnimplemented",
            "",
        ] {
            assert!(KeyMapPress::parse(written).is_err(), "{written}");
        }
    }

    #[test]
    fn the_mouse_buttons_lapce_writes_parse_back_to_themselves() {
        use floem::ui_events::pointer::PointerButton;
        for (written, button) in [
            ("MouseMiddle", PointerButton::Auxiliary),
            ("MouseForward", PointerButton::X2),
            ("MouseBackward", PointerButton::X1),
        ] {
            for mods in [Modifiers::empty(), Modifiers::CONTROL] {
                let press = KeyMapPress {
                    key: KeyMapKey::Pointer(button),
                    mods,
                };
                assert!(press.reads_back(), "{press} with {mods:?}");
            }
            assert_eq!(
                KeyMapPress::parse(written).ok(),
                Some(vec![KeyMapPress {
                    key: KeyMapKey::Pointer(button),
                    mods: Modifiers::empty(),
                }]),
                "{written}"
            );
        }
        assert_eq!(
            KeyMapPress::parse("ctrl+MouseMiddle").ok(),
            Some(vec![KeyMapPress {
                key: KeyMapKey::Pointer(PointerButton::Auxiliary),
                mods: Modifiers::CONTROL,
            }]),
        );
    }

    fn fixture(tsv: &str) -> Vec<Vec<&str>> {
        tsv.lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| line.split('\t').collect())
            .collect()
    }

    fn os_named(name: &str) -> Os {
        match name {
            "linux" => Os::Linux,
            "macos" => Os::MacOs,
            "windows" => Os::Windows,
            other => panic!("no OS {other}"),
        }
    }

    #[test]
    fn vscode_label_tests_hold_for_the_same_presses() {
        let mut wrong = Vec::new();
        for row in fixture(include_str!("testdata/vscode_labels.tsv")) {
            let os = os_named(row[0]);
            let presses = KeyMapPress::parse(row[1]).unwrap();
            let label = presses.iter().map(|press| press.label_on(os)).join(" ");
            if label != row[2] {
                wrong
                    .push(format!("{os:?} {}: {label}, VS Code {}", row[1], row[2]));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_named_key_is_labelled_by_its_vscode_ui_name_or_keeps_its_own() {
        let rows = fixture(include_str!("testdata/vscode_key_names.tsv"));
        let mut wrong = Vec::new();
        for name in KEY_NAMES {
            let KeyMapKey::Logical(Key::Named(named)) = name.parse().unwrap() else {
                continue;
            };
            if !rows.iter().any(|row| row[0].parse().ok() == Some(named)) {
                wrong.push(format!("{name} has no row"));
            }
        }
        for row in &rows {
            let named: NamedKey = row[0].parse().unwrap();
            if matches!(
                named,
                NamedKey::Control | NamedKey::Shift | NamedKey::Alt | NamedKey::Meta
            ) {
                // A modifier key shows as its modifier instead.
                continue;
            }
            let pressed = press(KeyMapKey::Logical(Key::Named(named)));
            for os in [Os::Linux, Os::MacOs, Os::Windows] {
                // VS Code's usLayoutResolvedKeybinding draws the arrows on macOS.
                let arrow = match (os, &named) {
                    (Os::MacOs, NamedKey::ArrowLeft) => Some("←"),
                    (Os::MacOs, NamedKey::ArrowUp) => Some("↑"),
                    (Os::MacOs, NamedKey::ArrowRight) => Some("→"),
                    (Os::MacOs, NamedKey::ArrowDown) => Some("↓"),
                    _ => None,
                };
                let expected = match (arrow, row[2]) {
                    (Some(arrow), _) => arrow.to_string(),
                    (None, "-") => pressed.key.to_string(),
                    (None, ui_name) => ui_name.to_string(),
                };
                let label = pressed.label_on(os);
                if label != expected {
                    wrong.push(format!(
                        "{os:?} {}: {label}, expected {expected}",
                        row[0]
                    ));
                }
                let expected = match row[3] {
                    "-" => pressed.key.to_string().to_lowercase(),
                    settings_name => settings_name.to_string(),
                };
                let settings_form = pressed.settings_form_on(os);
                if settings_form != expected {
                    wrong.push(format!(
                        "{os:?} {}: settings form {settings_form}, expected {expected}",
                        row[0]
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn vscode_settings_label_tests_hold_for_the_same_presses() {
        let mut wrong = Vec::new();
        for row in fixture(include_str!("testdata/vscode_settings_labels.tsv")) {
            let os = os_named(row[0]);
            let presses = KeyMapPress::parse(row[1]).unwrap();
            let form = presses
                .iter()
                .map(|press| press.settings_form_on(os))
                .join(" ");
            if form != row[2] {
                wrong.push(format!("{os:?} {}: {form}, VS Code {}", row[1], row[2]));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn physical_pointer_and_unnamed_keys_keep_their_labels() {
        for (key, label) in [
            (KeyMapKey::Physical(Code::KeyA), "[KeyA]"),
            (
                KeyMapKey::Pointer(
                    floem::ui_events::pointer::PointerButton::Auxiliary,
                ),
                "MouseMiddle",
            ),
            (KeyMapKey::Logical(Key::Named(NamedKey::Copy)), "Copy"),
            (KeyMapKey::Logical(Key::Character("ß".into())), "ß"),
        ] {
            for os in [Os::Linux, Os::MacOs, Os::Windows] {
                assert_eq!(press(key.clone()).label_on(os), label, "{os:?}");
            }
        }
    }

    #[test]
    fn a_lone_modifier_key_labels_as_its_modifier_once() {
        for (key, written) in [
            (NamedKey::Control, "ctrl"),
            (NamedKey::Shift, "shift"),
            (NamedKey::Alt, "alt"),
            (NamedKey::Meta, "meta"),
        ] {
            for (os, label) in [
                (Os::MacOs, ["⌃", "⇧", "⌥", "⌘"]),
                (Os::Windows, ["Ctrl", "Shift", "Alt", "Windows"]),
                (Os::Linux, ["Ctrl", "Shift", "Alt", "Super"]),
            ] {
                let expected = match key {
                    NamedKey::Control => label[0],
                    NamedKey::Shift => label[1],
                    NamedKey::Alt => label[2],
                    _ => label[3],
                };
                let alone = press(KeyMapKey::Logical(Key::Named(key)));
                assert_eq!(alone.label_on(os), expected, "{os:?} {key:?}");
                let held = KeyMapPress::parse(&format!("{written}+{key}"))
                    .unwrap()
                    .remove(0);
                assert_eq!(held.label_on(os), expected, "{os:?} {written}+{key}");
                let settings_form = match (os, key) {
                    (Os::MacOs, NamedKey::Meta) => "cmd",
                    (Os::Windows, NamedKey::Meta) => "win",
                    _ => written,
                };
                assert_eq!(
                    alone.settings_form_on(os),
                    settings_form,
                    "{os:?} {key:?}"
                );
                assert_eq!(
                    held.settings_form_on(os),
                    settings_form,
                    "{os:?} {written}+{key}"
                );
            }
        }
    }

    #[test]
    fn a_binding_is_found_by_its_label_its_text_its_os_text_or_vscodes_settings_form()
     {
        let binding = |written: &str| KeyMap {
            key: KeyMapPress::parse(written).unwrap(),
            modes: Modes::empty(),
            when: None,
            command: "palette.command".into(),
        };
        for (os, written, query, found) in [
            (Os::MacOs, "meta+shift+p", "⇧⌘P", true),
            (Os::MacOs, "meta+shift+p", "⇧⌘p", true),
            (Os::MacOs, "meta+shift+p", "meta+shift+p", true),
            (Os::MacOs, "meta+shift+p", "Meta+Shift+P", true),
            (Os::MacOs, "meta+shift+p", "shift+cmd+p", true),
            (Os::MacOs, "meta+shift+p", "cmd+shift+p", true),
            (Os::MacOs, "alt+meta+up", "alt+cmd+up", true),
            (Os::Linux, "meta+shift+up", "shift+meta+up", true),
            (Os::Windows, "meta+shift+p", "win+shift+p", true),
            (Os::Windows, "ctrl+alt+meta+k", "ctrl+alt+win+k", true),
            (Os::MacOs, "meta+shift+p", "ctrl+shift+p", false),
            (Os::Windows, "meta+shift+p", "shift+win+p", true),
            (Os::Linux, "ctrl+alt+meta+k", "ctrl+alt+meta+k", true),
            (Os::Linux, "meta+shift+delete", "shift+meta+delete", true),
            (Os::Windows, "ctrl+shift+p", "ctrl+shift+p", true),
            (Os::Linux, "ctrl+shift+p", "Ctrl+Shift+P", true),
            (Os::Linux, "ctrl+shift+p", "ctrl+shift", true),
            (Os::Linux, "ctrl+k ctrl+s", "ctrl+k ctrl+s", true),
            (Os::Windows, "ctrl+shift+p", "alt+p", false),
        ] {
            assert_eq!(
                binding(written).keys_match_on(query, os),
                found,
                "{os:?} {written}: {query}"
            );
        }
    }

    #[test]
    fn a_press_is_labelled_as_vscode_labels_it_on_each_os() {
        for (os, written, label) in [
            (Os::MacOs, "meta+shift+p", "⇧⌘P"),
            (
                Os::Windows,
                "ctrl+shift+alt+meta+k",
                "Ctrl+Shift+Alt+Windows+K",
            ),
            (Os::Linux, "meta+a", "Super+A"),
        ] {
            let press = KeyMapPress::parse(written).unwrap().remove(0);
            assert_eq!(press.label_on(os), label, "{os:?}: {written}");
        }
    }

    #[test]
    fn a_press_with_every_modifier_loads_back_from_its_text() {
        let press = KeyMapPress {
            key: KeyMapKey::Logical(Key::Character("/".into())),
            mods: Modifiers::CONTROL
                | Modifiers::ALT
                | Modifiers::META
                | Modifiers::SHIFT,
        };
        assert!(press.reads_back(), "{press}");
    }

    /// Every key name a binding can be written with, other than characters and `[Code]`.
    const KEY_NAMES: [&str; 67] = [
        "esc",
        "space",
        "bs",
        "up",
        "down",
        "left",
        "right",
        "del",
        "alt",
        "altgraph",
        "capslock",
        "control",
        "fn",
        "fnlock",
        "meta",
        "numlock",
        "scrolllock",
        "shift",
        "super",
        "enter",
        "tab",
        "arrowdown",
        "arrowleft",
        "arrowright",
        "arrowup",
        "end",
        "home",
        "pagedown",
        "pageup",
        "backspace",
        "copy",
        "cut",
        "delete",
        "insert",
        "paste",
        "undo",
        "again",
        "contextmenu",
        "escape",
        "find",
        "help",
        "pause",
        "play",
        "props",
        "select",
        "eject",
        "power",
        "printscreen",
        "wakeup",
        "convert",
        "nonconvert",
        "hiragana",
        "katakana",
        "f1",
        "f2",
        "f3",
        "f4",
        "f5",
        "f6",
        "f7",
        "f8",
        "f9",
        "f10",
        "f11",
        "f12",
        "mediastop",
        "open",
    ];

    #[test]
    fn every_key_name_reads_back_from_its_display() {
        let wrong = KEY_NAMES
            .into_iter()
            .filter_map(|name| {
                let key: KeyMapKey = name.parse().unwrap();
                let shown = key.to_string();
                (shown.parse::<KeyMapKey>().ok() != Some(key.clone()))
                    .then(|| format!("{name} shows as {shown}"))
            })
            .collect::<Vec<_>>();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_press_reads_back_only_when_its_binding_loads_as_itself() {
        for (what, press, reads_back) in [
            (
                "ctrl+/",
                KeyMapPress::parse("ctrl+/").unwrap().remove(0),
                true,
            ),
            (
                "space",
                KeyMapPress::parse("shift+space").unwrap().remove(0),
                true,
            ),
            (
                "ф",
                press(KeyMapKey::Logical(Key::Character("ф".into()))),
                true,
            ),
            ("[f5]", KeyMapPress::parse("[f5]").unwrap().remove(0), true),
            ("KeyA by code", press(KeyMapKey::Physical(Code::KeyA)), true),
            (
                "Control alone",
                press(KeyMapKey::Logical(Key::Named(NamedKey::Control))),
                true,
            ),
            (
                "an unnamed key",
                press(KeyMapKey::Logical(Key::Named(NamedKey::BrowserBack))),
                false,
            ),
        ] {
            assert_eq!(press.reads_back(), reads_back, "{what}");
        }
    }
}
