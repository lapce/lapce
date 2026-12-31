pub mod condition;
mod key;
pub mod keymap;
mod loader;
mod press;
mod virtual_key;

use std::{path::PathBuf, rc::Rc, str::FromStr, time::SystemTime};

use anyhow::Result;
use floem::{
    event::KeyEvent,
    menu::Accelerator,
    reactive::{RwSignal, Scope, SignalUpdate, SignalWith},
    ui_events::{
        keyboard::{Key, Modifiers, NamedKey},
        pointer::{PointerButton, PointerButtonEvent},
    },
};
use indexmap::IndexMap;
use itertools::Itertools;
use lapce_core::mode::{Mode, Modes};

pub use self::press::KeyPress;
use self::{
    key::KeyInput,
    keymap::{KeyMap, KeyMapKey, KeyMapPress},
    loader::{KeyMapLoader, KeyMaps, is_only_modal},
};
use crate::{
    command::{CommandExecuted, CommandKind, LapceCommand, lapce_internal_commands},
    config::LapceConfig,
    keypress::{
        condition::{CheckCondition, Condition},
        keymap::KeymapMatch,
    },
    tracing::*,
};

const DEFAULT_KEYMAPS_COMMON: &str =
    include_str!("../../defaults/keymaps-common.toml");
const DEFAULT_KEYMAPS_MACOS: &str =
    include_str!("../../defaults/keymaps-macos.toml");
const DEFAULT_KEYMAPS_NONMACOS: &str =
    include_str!("../../defaults/keymaps-nonmacos.toml");

pub trait KeyPressFocus: std::fmt::Debug {
    fn get_mode(&self) -> Mode;

    /// Whether keys bound for `modes` alone are for this focus.
    fn is_in_modes(&self, modes: Modes) -> bool {
        modes.contains(self.get_mode().into())
    }

    fn check_condition(&self, condition: Condition) -> bool;

    fn run_command(
        &self,
        command: &LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted;

    fn expect_char(&self) -> bool {
        false
    }

    fn focus_only(&self) -> bool {
        false
    }

    fn receive_char(&self, c: &str);

    /// Whether a person without modal editing reads here, with the keys of the modal modes.
    fn only_reads(&self) -> bool {
        false
    }

    /// Whether [`KeyPressFocus::receive_char`] has a use for text. The keys of text are left to
    /// floem where it has none: there Space presses the button that has the focus.
    fn takes_text(&self) -> bool {
        true
    }

    /// Shows an input method's uncommitted text at the cursor, or clears it when `text` is
    /// empty. `cursor` is the byte range of the input method's cursor within `text`.
    fn ime_preedit(&self, _text: &str, _cursor: Option<(usize, usize)>) {}

    /// Inserts an input method's committed text.
    fn ime_commit(&self, text: &str) {
        self.receive_char(text);
    }
}
impl KeyPressFocus for () {
    fn get_mode(&self) -> Mode {
        Mode::Normal
    }

    fn check_condition(&self, _condition: Condition) -> bool {
        false
    }

    fn run_command(
        &self,
        _command: &LapceCommand,
        _count: Option<usize>,
        _mods: Modifiers,
    ) -> CommandExecuted {
        CommandExecuted::No
    }

    fn expect_char(&self) -> bool {
        false
    }

    fn focus_only(&self) -> bool {
        false
    }

    fn receive_char(&self, _c: &str) {}

    fn takes_text(&self) -> bool {
        false
    }
}
impl KeyPressFocus for Box<dyn KeyPressFocus> {
    fn get_mode(&self) -> Mode {
        (**self).get_mode()
    }

    fn is_in_modes(&self, modes: Modes) -> bool {
        (**self).is_in_modes(modes)
    }

    fn check_condition(&self, condition: Condition) -> bool {
        (**self).check_condition(condition)
    }

    fn run_command(
        &self,
        command: &LapceCommand,
        count: Option<usize>,
        mods: Modifiers,
    ) -> CommandExecuted {
        (**self).run_command(command, count, mods)
    }

    fn expect_char(&self) -> bool {
        (**self).expect_char()
    }

    fn focus_only(&self) -> bool {
        (**self).focus_only()
    }

    fn receive_char(&self, c: &str) {
        (**self).receive_char(c)
    }

    fn only_reads(&self) -> bool {
        (**self).only_reads()
    }

    fn takes_text(&self) -> bool {
        (**self).takes_text()
    }

    fn ime_preedit(&self, text: &str, cursor: Option<(usize, usize)>) {
        (**self).ime_preedit(text, cursor)
    }

    fn ime_commit(&self, text: &str) {
        (**self).ime_commit(text)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum EventRef<'a> {
    Keyboard(&'a KeyEvent),
    Pointer(&'a PointerButtonEvent),
}

impl<'a> From<&'a KeyEvent> for EventRef<'a> {
    fn from(ev: &'a KeyEvent) -> Self {
        Self::Keyboard(ev)
    }
}

impl<'a> From<&'a PointerButtonEvent> for EventRef<'a> {
    fn from(ev: &'a PointerButtonEvent) -> Self {
        Self::Pointer(ev)
    }
}

pub struct KeyPressHandle {
    pub handled: bool,
    pub keypress: KeyPress,
    pub keymatch: KeymapMatch,
}

impl KeyPressHandle {
    /// Whether the press was a dead key that matched a binding, so its accent must not compose
    /// with the next press.
    fn clears_dead_key(&self) -> bool {
        self.keypress.is_dead() && !matches!(self.keymatch, KeymapMatch::None)
    }
}

#[derive(Clone, Debug)]
pub struct KeyPressData {
    count: RwSignal<Option<usize>>,
    pending_keypress: RwSignal<(Vec<KeyPress>, Option<SystemTime>)>,
    pub commands: Rc<IndexMap<String, LapceCommand>>,
    pub keymaps: Rc<KeyMaps>,
    pub command_keymaps: Rc<IndexMap<String, Vec<KeyMap>>>,
    pub commands_with_keymap: Rc<Vec<KeyMap>>,
    pub commands_without_keymap: Rc<Vec<LapceCommand>>,
    /// `core.shortcuts-by-position`: match the 47 US character keys by their US character.
    by_position: bool,
    modal: bool,
}

impl KeyPressData {
    pub fn new(cx: Scope, config: &LapceConfig) -> Self {
        let (keymaps, command_keymaps) =
            Self::get_keymaps(config).unwrap_or((IndexMap::new(), IndexMap::new()));
        let mut keypress = Self {
            count: cx.create_rw_signal(None),
            pending_keypress: cx.create_rw_signal((Vec::new(), None)),
            keymaps: Rc::new(keymaps),
            command_keymaps: Rc::new(command_keymaps),
            commands: Rc::new(lapce_internal_commands()),
            commands_with_keymap: Rc::new(Vec::new()),
            commands_without_keymap: Rc::new(Vec::new()),
            by_position: false,
            modal: false,
        };
        keypress.read_settings(config);
        keypress.load_commands();
        keypress
    }

    /// The key for `command`'s entry in a menu bar, which takes it whatever has the focus: its
    /// first that is one press and holds everywhere. A key that another command was given later,
    /// under a condition or as the start of its own, is that command's.
    pub fn menu_key(&self, command: &str) -> Option<Accelerator> {
        let is_last = |keymap: &&KeyMap| {
            let same = self.keymaps.get(&keymap.key).into_iter().flatten();
            let last = same.max_by_key(|(order, _)| *order);
            last.is_some_and(|(_, last)| last.command == command)
        };
        let keymaps = self.command_keymaps.get(command)?;
        let keymap = keymaps
            .iter()
            .filter(|keymap| {
                keymap.key.len() == 1
                    && keymap.when.is_none()
                    && keymap.modes.is_empty()
            })
            .find(is_last)?;
        keymap.text().replace("Meta+", "Cmd+").parse().ok()
    }

    /// Whether a command has `key` in some state, or as the start of its own.
    pub fn is_taken(&self, key: &str) -> bool {
        let presses = KeyMapPress::parse(key).expect("a key");
        let keymaps = self.keymaps.get(&presses);
        keymaps.is_some_and(|keymaps| !keymaps.is_empty())
    }

    pub fn update_keymaps(&mut self, config: &LapceConfig) {
        self.read_settings(config);
        if let Ok((new_keymaps, new_command_keymaps)) = Self::get_keymaps(config) {
            self.keymaps = Rc::new(new_keymaps);
            self.command_keymaps = Rc::new(new_command_keymaps);
            self.load_commands();
        }
    }

    /// Takes the settings that change how presses match.
    fn read_settings(&mut self, config: &LapceConfig) {
        self.by_position = config.core.shortcuts_by_position;
        self.modal = config.core.modal;
    }

    fn load_commands(&mut self) {
        let mut commands_with_keymap = Vec::new();
        let mut commands_without_keymap = Vec::new();
        for (_, keymaps) in self.command_keymaps.iter() {
            for keymap in keymaps.iter() {
                if self.commands.get(&keymap.command).is_some() {
                    commands_with_keymap.push(keymap.clone());
                }
            }
        }

        for (_, cmd) in self.commands.iter() {
            if self
                .command_keymaps
                .get(cmd.kind.str())
                .map(|x| x.is_empty())
                .unwrap_or(true)
            {
                commands_without_keymap.push(cmd.clone());
            }
        }

        self.commands_with_keymap = Rc::new(commands_with_keymap);
        self.commands_without_keymap = Rc::new(commands_without_keymap);
    }

    fn handle_count<T: KeyPressFocus + ?Sized>(
        &self,
        focus: &T,
        keypress: &KeyPress,
    ) -> bool {
        if takes_text(focus) {
            return false;
        }

        if let Some(KeyMapPress {
            key: KeyMapKey::Logical(Key::Character(c)),
            mods,
        }) = keypress.typed_form(self.by_position)
        {
            if !mods.is_empty() {
                return false;
            }
            if let Ok(n) = c.parse::<usize>() {
                if self.count.with_untracked(|count| count.is_some()) || n > 0 {
                    self.count
                        .update(|count| *count = Some(count.unwrap_or(0) * 10 + n));
                    return true;
                }
            }
        }

        false
    }

    fn run_command<T: KeyPressFocus + ?Sized>(
        &self,
        command: &str,
        count: Option<usize>,
        mods: Modifiers,
        focus: &T,
    ) -> CommandExecuted {
        if let Some(cmd) = self.commands.get(command) {
            focus.run_command(cmd, count, mods)
        } else {
            CommandExecuted::No
        }
    }

    pub fn keypress<'a>(event: impl Into<EventRef<'a>>) -> Option<KeyPress> {
        let event = event.into();

        let keypress = match event {
            EventRef::Keyboard(ev) => KeyPress {
                key: KeyInput::Keyboard {
                    logical: ev.key.clone(),
                    physical: ev.code,
                    key_without_modifiers: ev.key_without_modifiers.clone(),
                    dead_char: ev.dead_char,
                    repeat: ev.repeat,
                },
                mods: Self::get_key_modifiers(ev),
            },
            EventRef::Pointer(ev) => KeyPress {
                key: KeyInput::Pointer(ev.button?),
                mods: ev.state.modifiers,
            },
        };
        Some(keypress)
    }

    pub fn key_down<'a, T: KeyPressFocus + ?Sized>(
        &self,
        event: impl Into<EventRef<'a>>,
        focus: &T,
    ) -> KeyPressHandle {
        let keypress = match Self::keypress(event) {
            Some(keypress) => keypress,
            None => {
                return KeyPressHandle {
                    handled: false,
                    keymatch: KeymapMatch::None,
                    keypress: KeyPress {
                        key: KeyInput::Pointer(PointerButton::Primary),
                        mods: Modifiers::empty(),
                    },
                };
            }
        };

        let handle = self.key_press_down(keypress, focus);
        if handle.clears_dead_key() {
            floem::window::Window::current().reset_dead_keys();
        }
        handle
    }

    /// Whether `event` is a shortcut's that a field would take for its text: one that goes on with
    /// the shortcut that the keys before it began, or a bound one with Alt. A key that does not
    /// go on with a shortcut ends it.
    pub fn comes_before_a_field<'a, T: KeyPressFocus + ?Sized>(
        &self,
        event: impl Into<EventRef<'a>>,
        focus: &T,
    ) -> bool {
        let Some(keypress) = Self::keypress(event) else {
            return false;
        };
        let with_alt = keypress.mods.contains(Modifiers::ALT)
            && !keypress
                .mods
                .intersects(Modifiers::CONTROL | Modifiers::META);
        let bound = |presses: &[KeyPress]| {
            self.match_keymap(presses, focus) != KeymapMatch::None
        };
        let (mut presses, last_time) =
            self.pending_keypress.with_untracked(Clone::clone);
        if !presses.is_empty() {
            let is_late = last_time.is_some_and(|last_time| {
                last_time.elapsed().is_ok_and(|x| x.as_millis() > 1000)
            });
            presses.push(keypress.clone());
            if !is_late && bound(&presses) {
                return true;
            }
            if keypress.is_modifier() {
                return false;
            }
            self.pending_keypress.set((Vec::new(), None));
        }
        with_alt && bound(&[keypress])
    }

    /// Whether a sequence of keys has begun that the next one can go on with.
    pub fn is_in_a_sequence(&self) -> bool {
        self.first_of_sequence().is_some()
    }

    fn first_of_sequence(&self) -> Option<KeyPress> {
        self.pending_keypress
            .with_untracked(|(presses, last_time)| {
                let is_late = last_time.is_some_and(|last_time| {
                    last_time.elapsed().is_ok_and(|x| x.as_millis() > 1000)
                });
                presses.first().filter(|_| !is_late).cloned()
            })
    }

    /// Whether `event` types a character, or goes on with a sequence whose first key does. With
    /// AltGr or Option it does not where `reader` has no use for the character and `other`, which
    /// takes what types none, has a binding on the key.
    pub fn types_a_character<'a, T: KeyPressFocus + ?Sized>(
        &self,
        event: impl Into<EventRef<'a>>,
        reader: &T,
        other: &T,
    ) -> bool {
        let first = self.first_of_sequence().or_else(|| Self::keypress(event));
        first.is_some_and(|press| self.is_a_character(&press, reader, other))
    }

    fn is_a_character<T: KeyPressFocus + ?Sized>(
        &self,
        press: &KeyPress,
        reader: &T,
        other: &T,
    ) -> bool {
        let is_bound = |focus| {
            let press = std::slice::from_ref(press);
            self.match_keymap(press, focus) != KeymapMatch::None
        };
        press.types_a_character(self.by_position)
            && (press.gives_a_character()
                || reader.expect_char()
                || is_bound(reader)
                || !is_bound(other))
    }

    /// Resolves one key or button press against the keymaps and the focus.
    fn key_press_down<T: KeyPressFocus + ?Sized>(
        &self,
        keypress: KeyPress,
        focus: &T,
    ) -> KeyPressHandle {
        if self.handle_count(focus, &keypress) {
            return KeyPressHandle {
                handled: true,
                keymatch: KeymapMatch::None,
                keypress,
            };
        }

        // Shift, held for the next key of a sequence, does not end it.
        if keypress.is_modifier() {
            let mut presses = self
                .pending_keypress
                .with_untracked(|(presses, _)| presses.clone());
            if !presses.is_empty() {
                presses.push(keypress.clone());
                if self.match_keymap(&presses, focus) == KeymapMatch::None {
                    return KeyPressHandle {
                        handled: false,
                        keymatch: KeymapMatch::None,
                        keypress,
                    };
                }
            }
        }

        self.pending_keypress
            .update(|(pending_keypress, last_time)| {
                let last_time = last_time.replace(SystemTime::now());
                if let Some(last_time_val) = last_time {
                    if last_time_val
                        .elapsed()
                        .map(|x| x.as_millis() > 1000)
                        .unwrap_or_default()
                    {
                        pending_keypress.clear();
                    }
                }
                pending_keypress.push(keypress.clone());
            });

        let keymatch =
            self.pending_keypress
                .with_untracked(|(pending_keypress, _)| {
                    self.match_keymap(pending_keypress, focus)
                });
        self.handle_keymatch(focus, keymatch, keypress)
    }

    pub fn handle_keymatch<T: KeyPressFocus + ?Sized>(
        &self,
        focus: &T,
        keymatch: KeymapMatch,
        keypress: KeyPress,
    ) -> KeyPressHandle {
        let mods = keypress.mods;
        match &keymatch {
            KeymapMatch::Full(command) => {
                self.pending_keypress
                    .update(|(pending_keypress, last_time)| {
                        last_time.take();
                        pending_keypress.clear();
                    });
                let count = self.count.try_update(|count| count.take()).unwrap();
                let handled = self.run_command(command, count, mods, focus)
                    == CommandExecuted::Yes;
                return KeyPressHandle {
                    handled,
                    keymatch,
                    keypress,
                };
            }
            KeymapMatch::Multiple(commands) => {
                self.pending_keypress
                    .update(|(pending_keypress, last_time)| {
                        last_time.take();
                        pending_keypress.clear();
                    });
                let count = self.count.try_update(|count| count.take()).unwrap();
                for command in commands {
                    let handled = self.run_command(command, count, mods, focus)
                        == CommandExecuted::Yes;
                    if handled {
                        return KeyPressHandle {
                            handled,
                            keymatch,
                            keypress,
                        };
                    }
                }

                return KeyPressHandle {
                    handled: false,
                    keymatch,
                    keypress,
                };
            }
            KeymapMatch::Prefix => {
                // Here pending_keypress contains only a prefix of some keymap, so let's keep
                // collecting key presses.
                return KeyPressHandle {
                    handled: true,
                    keymatch,
                    keypress,
                };
            }
            KeymapMatch::None => {
                self.pending_keypress
                    .update(|(pending_keypress, last_time)| {
                        pending_keypress.clear();
                        last_time.take();
                    });
                if focus.get_mode() == Mode::Insert {
                    let old_keypress = keypress.clone();
                    let mut forms =
                        keypress.forms(takes_text(focus), self.by_position);
                    for form in &mut forms {
                        form.mods.set(Modifiers::SHIFT, false);
                    }
                    forms.dedup();
                    if let KeymapMatch::Full(command) =
                        self.match_forms(&[forms], focus)
                    {
                        if let Some(cmd) = self.commands.get(&command) {
                            if let CommandKind::Move(_) = cmd.kind {
                                let handled = focus.run_command(cmd, None, mods)
                                    == CommandExecuted::Yes;
                                return KeyPressHandle {
                                    handled,
                                    keymatch,
                                    keypress: old_keypress,
                                };
                            }
                        }
                    }
                }
            }
        }

        let mut mods = keypress.mods;

        #[cfg(target_os = "macos")]
        {
            mods.set(Modifiers::SHIFT, false);
            mods.set(Modifiers::ALT, false);
        }
        #[cfg(not(target_os = "macos"))]
        {
            mods.set(Modifiers::SHIFT, false);
            mods.set(Modifiers::ALT_GRAPH, false);
        }
        if mods.is_empty() && focus.takes_text() {
            if let KeyInput::Keyboard { logical, .. } = &keypress.key {
                if let Key::Character(c) = logical {
                    focus.receive_char(c);
                    self.count.set(None);
                    return KeyPressHandle {
                        handled: true,
                        keymatch,
                        keypress,
                    };
                }
            }
        }

        KeyPressHandle {
            handled: false,
            keymatch,
            keypress,
        }
    }

    fn get_key_modifiers(key_event: &KeyEvent) -> Modifiers {
        let mut mods = key_event.modifiers;

        match &key_event.key {
            Key::Named(NamedKey::Shift) => mods.set(Modifiers::SHIFT, false),
            Key::Named(NamedKey::Alt) => mods.set(Modifiers::ALT, false),
            Key::Named(NamedKey::Meta) => mods.set(Modifiers::META, false),
            Key::Named(NamedKey::Control) => mods.set(Modifiers::CONTROL, false),
            Key::Named(NamedKey::AltGraph) => mods.set(Modifiers::ALT_GRAPH, false),
            _ => (),
        }

        mods
    }

    fn match_keymap<T: KeyPressFocus + ?Sized>(
        &self,
        keypresses: &[KeyPress],
        check: &T,
    ) -> KeymapMatch {
        let takes_text = takes_text(check);
        let forms: Vec<Vec<KeyMapPress>> = keypresses
            .iter()
            .map(|k| {
                let mut forms = k.forms(takes_text, self.by_position);
                // A focus waiting for a character takes the one this press gives, before any
                // binding on the key's position.
                if check.expect_char() && k.gives_a_character() {
                    forms.retain(|form| !matches!(form.key, KeyMapKey::Physical(_)));
                }
                forms
            })
            .filter(|forms| !forms.is_empty())
            .collect();
        self.match_forms(&forms, check)
    }

    /// Matches a sequence given each press's forms: a binding matches when each of its presses
    /// equals one of that press's forms. The candidates of every combination of forms are taken
    /// in load order, then decide Full, Multiple, Prefix or None as for a single form.
    fn match_forms<T: KeyPressFocus + ?Sized>(
        &self,
        forms: &[Vec<KeyMapPress>],
        check: &T,
    ) -> KeymapMatch {
        if forms.is_empty() {
            return KeymapMatch::None;
        }
        let mut matches: Vec<(usize, &KeyMap)> = forms
            .iter()
            .multi_cartesian_product()
            .filter_map(|sequence| {
                let sequence: Vec<KeyMapPress> =
                    sequence.into_iter().cloned().collect();
                let keymaps = self.keymaps.get(&sequence)?;
                let expects_char = check.expect_char()
                    && sequence.len() == 1
                    && sequence[0].is_char();
                Some(
                    keymaps
                        .iter()
                        .filter(move |_| !expects_char)
                        .map(|(order, keymap)| (*order, keymap)),
                )
            })
            .flatten()
            .filter(|(_, keymap)| {
                if !self.modal && is_only_modal(keymap.modes) && !check.only_reads()
                {
                    return false;
                }
                if !keymap.modes.is_empty() && !check.is_in_modes(keymap.modes) {
                    return false;
                }
                if let Some(condition) = &keymap.when {
                    if !Self::check_condition(condition, check) {
                        return false;
                    }
                }
                true
            })
            .collect();
        matches.sort_by_key(|(order, _)| *order);

        let full = |keymap: &KeyMap| keymap.key.len() == forms.len();
        if matches.is_empty() {
            KeymapMatch::None
        } else if matches.len() == 1 && full(matches[0].1) {
            KeymapMatch::Full(matches[0].1.command.clone())
        } else if matches.len() > 1 && matches.iter().all(|(_, m)| full(m)) {
            KeymapMatch::Multiple(
                matches
                    .iter()
                    .rev()
                    .map(|(_, m)| m.command.clone())
                    .collect(),
            )
        } else {
            KeymapMatch::Prefix
        }
    }

    fn check_condition<T: KeyPressFocus + ?Sized>(
        condition: &str,
        check: &T,
    ) -> bool {
        fn check_one_condition<T: KeyPressFocus + ?Sized>(
            condition: &str,
            check: &T,
        ) -> bool {
            let trimmed = condition.trim();
            if let Some(stripped) = trimmed.strip_prefix('!') {
                if let Ok(condition) = Condition::from_str(stripped) {
                    !check.check_condition(condition)
                } else {
                    true
                }
            } else if let Ok(condition) = Condition::from_str(trimmed) {
                check.check_condition(condition)
            } else {
                false
            }
        }

        match CheckCondition::parse_first(condition) {
            CheckCondition::Single(condition) => {
                check_one_condition(condition, check)
            }
            CheckCondition::Or(left, right) => {
                let left = check_one_condition(left, check);
                let right = Self::check_condition(right, check);

                left || right
            }
            CheckCondition::And(left, right) => {
                let left = check_one_condition(left, check);
                let right = Self::check_condition(right, check);

                left && right
            }
        }
    }

    fn get_keymaps(
        config: &LapceConfig,
    ) -> Result<(KeyMaps, IndexMap<String, Vec<KeyMap>>)> {
        let is_modal = config.core.modal;

        let mut loader = KeyMapLoader::new();

        if let Err(err) = loader.load_from_str(
            DEFAULT_KEYMAPS_COMMON,
            is_modal,
            "defaults/keymaps-common.toml",
        ) {
            trace!(TraceLevel::ERROR, "Failed to load common defaults: {err}");
        }

        let (os_keymaps, os_keymaps_name) = if std::env::consts::OS == "macos" {
            (DEFAULT_KEYMAPS_MACOS, "defaults/keymaps-macos.toml")
        } else {
            (DEFAULT_KEYMAPS_NONMACOS, "defaults/keymaps-nonmacos.toml")
        };

        if let Err(err) = loader.load_from_str(os_keymaps, is_modal, os_keymaps_name)
        {
            trace!(TraceLevel::ERROR, "Failed to load OS defaults: {err}");
        }

        if let Some(path) = Self::file() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Err(err) = loader.load_from_str(
                    &content,
                    is_modal,
                    &path.display().to_string(),
                ) {
                    trace!(TraceLevel::WARN, "Failed to load from {path:?}: {err}");
                }
            }
        }

        Ok(loader.finalize())
    }

    pub fn file() -> Option<PathBuf> {
        LapceConfig::keymaps_file()
    }

    fn get_file_array() -> Option<toml_edit::ArrayOfTables> {
        let path = Self::file()?;
        let content = std::fs::read_to_string(path).ok()?;
        let document: toml_edit::Document = content.parse().ok()?;
        document
            .as_table()
            .get("keymaps")?
            .as_array_of_tables()
            .cloned()
    }

    pub fn update_file(keymap: &KeyMap, keys: &[KeyMapPress]) -> Option<()> {
        let mut array = Self::get_file_array().unwrap_or_default();
        Self::rebind(&mut array, keymap, keys)?;
        let mut table = toml_edit::Document::new();
        table.insert("keymaps", toml_edit::Item::ArrayOfTables(array));
        let path = Self::file()?;
        std::fs::write(path, table.to_string().as_bytes()).ok()?;
        None
    }

    /// Binds `keymap`'s command to `keys` in the user's `array`, or unbinds it when `keys` is
    /// empty.
    fn rebind(
        array: &mut toml_edit::ArrayOfTables,
        keymap: &KeyMap,
        keys: &[KeyMapPress],
    ) -> Option<()> {
        let index = array.iter().position(|value| {
            Some(keymap.command.as_str())
                == value.get("command").and_then(|c| c.as_str())
                && keymap.when.as_deref()
                    == value.get("when").and_then(|w| w.as_str())
                && keymap.modes == get_modes(value)
                && Some(keymap.key.clone())
                    == value
                        .get("key")
                        .and_then(|v| v.as_str())
                        .and_then(|key| KeyMapPress::parse(key).ok())
        });

        if let Some(index) = index {
            if !keys.is_empty() {
                array.get_mut(index)?.insert(
                    "key",
                    toml_edit::value(toml_edit::Value::from(keys.iter().join(" "))),
                );
            } else {
                array.remove(index);
            };
        } else {
            let mut table = toml_edit::Table::new();
            table.insert(
                "command",
                toml_edit::value(toml_edit::Value::from(keymap.command.clone())),
            );
            if !keymap.modes.is_empty() {
                table.insert(
                    "mode",
                    toml_edit::value(toml_edit::Value::from(
                        keymap.modes.to_string(),
                    )),
                );
            }
            if let Some(when) = keymap.when.as_ref() {
                table.insert(
                    "when",
                    toml_edit::value(toml_edit::Value::from(when.to_string())),
                );
            }

            if !keys.is_empty() {
                table.insert(
                    "key",
                    toml_edit::value(toml_edit::Value::from(keys.iter().join(" "))),
                );
                array.push(table.clone());
            }

            if !keymap.key.is_empty() {
                table.insert(
                    "key",
                    toml_edit::value(toml_edit::Value::from(
                        keymap.key.iter().join(" "),
                    )),
                );
                table.insert(
                    "command",
                    toml_edit::value(toml_edit::Value::from(format!(
                        "-{}",
                        keymap.command
                    ))),
                );
                array.push(table.clone());
            }
        }
        Some(())
    }
}

/// Whether `focus` takes the text a key types: Insert and Terminal modes (text inputs, the palette,
/// panels), and a focus waiting for a character (vim `f` and `t`, on-screen find).
fn takes_text<T: KeyPressFocus + ?Sized>(focus: &T) -> bool {
    focus.expect_char() || matches!(focus.get_mode(), Mode::Insert | Mode::Terminal)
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
    use std::{cell::RefCell, fmt::Write as _};

    use floem::{
        event::KeyEvent,
        reactive::{RwSignal, Scope, SignalGet},
        ui_events::{
            keyboard::{Code, Key, KeyboardEvent, Location, Modifiers, NamedKey},
            pointer::{
                PointerButton, PointerButtonEvent, PointerInfo, PointerState,
                PointerType,
            },
        },
    };
    use itertools::Itertools;
    use lapce_core::mode::{Mode, VisualMode};

    use super::{
        DEFAULT_KEYMAPS_COMMON, DEFAULT_KEYMAPS_MACOS, DEFAULT_KEYMAPS_NONMACOS,
        KeyPress, KeyPressData, KeyPressFocus, keymap::KeyMapPress,
        loader::KeyMapLoader,
    };
    use crate::{
        command::{CommandExecuted, LapceCommand, lapce_internal_commands},
        keypress::condition::Condition,
    };

    /// Bindings the default keymaps lack, so these presses have something to match.
    const TEST_KEYMAPS: &str = r#"
[[keymaps]]
key = "ctrl+shift+2"
command = "toggle_line_comment"

[[keymaps]]
key = "MouseForward"
command = "jump_location_forward"

[[keymaps]]
key = "MouseBackward"
command = "jump_location_backward"

[[keymaps]]
key = "Ctrl+MouseMiddle"
command = "goto_definition"
"#;

    /// Records what a press did: the commands it ran and the text it received.
    #[derive(Debug)]
    struct Focus {
        mode: Mode,
        ran: RefCell<Vec<String>>,
        /// The count each command ran with.
        counts: RefCell<Vec<Option<usize>>>,
        text: RefCell<String>,
        /// Waiting for a character, as after vim's `f`.
        expect_char: std::cell::Cell<bool>,
        /// Commands this focus does not handle.
        declines: RefCell<Vec<&'static str>>,
        /// The conditions that hold.
        holds: Vec<Condition>,
    }

    impl Focus {
        fn new(mode: Mode) -> Self {
            Self {
                mode,
                ran: Default::default(),
                counts: Default::default(),
                text: Default::default(),
                expect_char: Default::default(),
                declines: Default::default(),
                holds: Vec::new(),
            }
        }
    }

    impl KeyPressFocus for Focus {
        fn get_mode(&self) -> Mode {
            self.mode
        }

        fn check_condition(&self, condition: Condition) -> bool {
            self.holds.contains(&condition)
        }

        fn run_command(
            &self,
            command: &LapceCommand,
            count: Option<usize>,
            _mods: Modifiers,
        ) -> CommandExecuted {
            if self.declines.borrow().contains(&command.kind.str()) {
                return CommandExecuted::No;
            }
            self.ran.borrow_mut().push(command.kind.str().to_string());
            self.counts.borrow_mut().push(count);
            CommandExecuted::Yes
        }

        fn receive_char(&self, c: &str) {
            self.text.borrow_mut().push_str(c);
        }

        fn expect_char(&self) -> bool {
            self.expect_char.get()
        }
    }

    fn key(
        key: Key,
        code: Code,
        location: Location,
        key_without_modifiers: Key,
        repeat: bool,
        modifiers: Modifiers,
    ) -> KeyPress {
        let event = KeyEvent {
            event: KeyboardEvent {
                key,
                code,
                location,
                modifiers,
                repeat,
                ..Default::default()
            },
            key_without_modifiers,
            dead_char: None,
        };
        KeyPressData::keypress(&event).unwrap()
    }

    fn button(button: PointerButton, modifiers: Modifiers) -> KeyPress {
        let event = PointerButtonEvent {
            button: Some(button),
            pointer: PointerInfo {
                pointer_id: None,
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
            state: PointerState {
                modifiers,
                ..Default::default()
            },
        };
        KeyPressData::keypress(&event).unwrap()
    }

    fn character(c: &str) -> Key {
        Key::Character(c.into())
    }

    /// Each press: a name, the focus's mode and the press made from a floem event.
    fn presses() -> Vec<(&'static str, Mode, KeyPress)> {
        use Location::{Left, Numpad, Standard};
        vec![
            (
                "ctrl_shift_2_typing_at",
                Mode::Insert,
                key(
                    character("@"),
                    Code::Digit2,
                    Standard,
                    character("2"),
                    false,
                    Modifiers::CONTROL | Modifiers::SHIFT,
                ),
            ),
            (
                "dead_circumflex",
                Mode::Insert,
                key(
                    Key::Named(NamedKey::Dead),
                    Code::BracketLeft,
                    Standard,
                    character("^"),
                    false,
                    Modifiers::empty(),
                ),
            ),
            (
                "numpad_1",
                Mode::Insert,
                key(
                    character("1"),
                    Code::Numpad1,
                    Numpad,
                    character("1"),
                    false,
                    Modifiers::empty(),
                ),
            ),
            (
                "repeated_shift",
                Mode::Insert,
                key(
                    Key::Named(NamedKey::Shift),
                    Code::ShiftLeft,
                    Left,
                    Key::Named(NamedKey::Shift),
                    true,
                    Modifiers::SHIFT,
                ),
            ),
            (
                "mouse_forward",
                Mode::Normal,
                button(PointerButton::X2, Modifiers::empty()),
            ),
            (
                "mouse_back",
                Mode::Normal,
                button(PointerButton::X1, Modifiers::empty()),
            ),
            (
                "ctrl_mouse_middle",
                Mode::Normal,
                button(PointerButton::Auxiliary, Modifiers::CONTROL),
            ),
            (
                "shift_end_in_insert",
                Mode::Insert,
                key(
                    Key::Named(NamedKey::End),
                    Code::End,
                    Standard,
                    Key::Named(NamedKey::End),
                    false,
                    Modifiers::SHIFT,
                ),
            ),
            // macOS has no AltGr: winit reports either Option key as Alt, and floem sets
            // ALT_GRAPH only while a key whose logical key is AltGraph is held.
            #[cfg(not(target_os = "macos"))]
            (
                "altgr_q_typing_at",
                Mode::Insert,
                key(
                    character("@"),
                    Code::KeyQ,
                    Standard,
                    character("q"),
                    false,
                    Modifiers::ALT_GRAPH,
                ),
            ),
            (
                "plain_a",
                Mode::Insert,
                key(
                    character("a"),
                    Code::KeyA,
                    Standard,
                    character("a"),
                    false,
                    Modifiers::empty(),
                ),
            ),
            (
                "ctrl_s",
                Mode::Insert,
                key(
                    character("s"),
                    Code::KeyS,
                    Standard,
                    character("s"),
                    false,
                    Modifiers::CONTROL,
                ),
            ),
        ]
    }

    fn resolve_all() -> String {
        let mut loader = KeyMapLoader::new();
        for keymaps in [
            DEFAULT_KEYMAPS_COMMON,
            DEFAULT_KEYMAPS_NONMACOS,
            TEST_KEYMAPS,
        ] {
            loader.load_from_str(keymaps, false, "test").unwrap();
        }
        let (keymaps, command_keymaps) = loader.finalize();
        let cx = Scope::new();
        let data = KeyPressData {
            count: RwSignal::new(None),
            pending_keypress: RwSignal::new((Vec::new(), None)),
            commands: std::rc::Rc::new(lapce_internal_commands()),
            keymaps: std::rc::Rc::new(keymaps),
            command_keymaps: std::rc::Rc::new(command_keymaps),
            commands_with_keymap: Default::default(),
            commands_without_keymap: Default::default(),
            by_position: false,
            modal: false,
        };
        let mut out = String::new();
        for (name, mode, press) in presses() {
            let focus = Focus::new(mode);
            let handle = data.key_press_down(press, &focus);
            let _ = writeln!(
                out,
                "{name}\thandled={}\tran={:?}\ttext={:?}",
                handle.handled,
                focus.ran.borrow(),
                focus.text.borrow()
            );
        }
        cx.dispose();
        out
    }

    /// A key that waits for a second one would do nothing till that is pressed.
    #[test]
    fn no_key_of_review_waits_for_a_second_one() {
        let modes = [Mode::Normal, Mode::Visual(VisualMode::Normal)];
        for of_system in [DEFAULT_KEYMAPS_MACOS, DEFAULT_KEYMAPS_NONMACOS] {
            let mut data = modal_data("");
            let mut loader = KeyMapLoader::new();
            for keymaps in [DEFAULT_KEYMAPS_COMMON, of_system] {
                loader.load_from_str(keymaps, true, "defaults").unwrap();
            }
            data.keymaps = std::rc::Rc::new(loader.finalize().0);
            for (mode, letter) in
                modes.into_iter().cartesian_product("crusCRJKY".chars())
            {
                let mut focus = Focus::new(mode);
                focus.holds = vec![
                    Condition::ReviewOn,
                    Condition::DiffFocus,
                    Condition::EditorFocus,
                ];
                let own = letter.to_ascii_lowercase().to_string();
                let modifiers = match letter.is_uppercase() {
                    true => Modifiers::SHIFT,
                    false => Modifiers::empty(),
                };
                let code = match letter.to_ascii_lowercase() {
                    'c' => Code::KeyC,
                    'r' => Code::KeyR,
                    'u' => Code::KeyU,
                    's' => Code::KeyS,
                    'j' => Code::KeyJ,
                    'y' => Code::KeyY,
                    _ => Code::KeyK,
                };
                let press = typing(&letter.to_string(), code, &own, modifiers);
                data.key_press_down(press, &focus);
                let waits = data.pending_keypress.get_untracked().0;
                let waits = !waits.is_empty();
                assert!(!waits, "{letter} in {mode:?} waits");
            }
        }
    }

    /// The keymaps Lapce loads with modal editing on, the nonmacOS defaults and then `user`.
    fn modal_data(user: &str) -> KeyPressData {
        let mut loader = KeyMapLoader::new();
        for keymaps in [DEFAULT_KEYMAPS_COMMON, DEFAULT_KEYMAPS_NONMACOS] {
            loader.load_from_str(keymaps, true, "defaults").unwrap();
        }
        if !user.is_empty() {
            loader.load_from_str(user, true, "user").unwrap();
        }
        let (keymaps, command_keymaps) = loader.finalize();
        KeyPressData {
            count: RwSignal::new(None),
            pending_keypress: RwSignal::new((Vec::new(), None)),
            commands: std::rc::Rc::new(lapce_internal_commands()),
            keymaps: std::rc::Rc::new(keymaps),
            command_keymaps: std::rc::Rc::new(command_keymaps),
            commands_with_keymap: Default::default(),
            commands_without_keymap: Default::default(),
            by_position: false,
            modal: true,
        }
    }

    /// The commands `presses` run, in order, on a focus in Normal mode.
    fn ran_in_normal(data: &KeyPressData, presses: Vec<KeyPress>) -> Vec<String> {
        let focus = Focus::new(Mode::Normal);
        for press in presses {
            data.key_press_down(press, &focus);
        }
        focus.ran.take()
    }

    fn typing(c: &str, code: Code, own: &str, modifiers: Modifiers) -> KeyPress {
        key(
            character(c),
            code,
            Location::Standard,
            character(own),
            false,
            modifiers,
        )
    }

    /// A dead key press as winit reports it: logical Dead with its character `c`.
    fn dead(code: Code, c: char, own: Key, modifiers: Modifiers) -> KeyPress {
        let event = KeyEvent {
            event: KeyboardEvent {
                key: Key::Named(NamedKey::Dead),
                code,
                location: Location::Standard,
                modifiers,
                ..Default::default()
            },
            key_without_modifiers: own,
            dead_char: Some(c),
        };
        KeyPressData::keypress(&event).unwrap()
    }

    /// A dead key press the platform gives no character.
    fn dead_without_char(code: Code) -> KeyPress {
        key(
            Key::Named(NamedKey::Dead),
            code,
            Location::Standard,
            Key::Named(NamedKey::Unidentified),
            false,
            Modifiers::empty(),
        )
    }

    /// The keymaps Lapce loads with modal editing on from `user` alone.
    fn user_data(user: &str) -> KeyPressData {
        let mut loader = KeyMapLoader::new();
        loader.load_from_str(user, true, "user").unwrap();
        let (keymaps, command_keymaps) = loader.finalize();
        KeyPressData {
            count: RwSignal::new(None),
            pending_keypress: RwSignal::new((Vec::new(), None)),
            commands: std::rc::Rc::new(lapce_internal_commands()),
            keymaps: std::rc::Rc::new(keymaps),
            command_keymaps: std::rc::Rc::new(command_keymaps),
            commands_with_keymap: Default::default(),
            commands_without_keymap: Default::default(),
            by_position: false,
            modal: true,
        }
    }

    #[test]
    fn a_press_runs_a_binding_written_as_the_character_it_types() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"ctrl+/\"\ncommand = \"toggle_line_comment\"\n\n\
             [[keymaps]]\nkey = \"$\"\ncommand = \"line_end\"\nmode = \"n\"\n",
        );
        // German Ctrl+Shift+7 types `/`; US Shift+4 types `$`.
        let german_ctrl_slash = typing(
            "/",
            Code::Digit7,
            "7",
            Modifiers::CONTROL | Modifiers::SHIFT,
        );
        let us_dollar = typing("$", Code::Digit4, "4", Modifiers::SHIFT);
        assert_eq!(
            ran_in_normal(&data, vec![german_ctrl_slash]),
            ["toggle_line_comment"]
        );
        assert_eq!(ran_in_normal(&data, vec![us_dollar]), ["line_end"]);
        cx.dispose();
    }

    #[test]
    fn shift_held_for_the_next_key_does_not_end_a_sequence() {
        let cx = Scope::new();
        let shift = |code| {
            let shift = Key::Named(NamedKey::Shift);
            let left = Location::Left;
            key(shift.clone(), code, left, shift, false, Modifiers::empty())
        };
        let data = modal_data("");
        let bracket = typing("]", Code::BracketRight, "]", Modifiers::empty());
        let brace = typing("}", Code::BracketRight, "]", Modifiers::SHIFT);
        let presses = vec![bracket.clone(), shift(Code::ShiftLeft), brace];
        let ran = ran_in_normal(&data, presses);
        assert_eq!(ran, ["next_unmatched_right_curly_bracket"]);

        // A binding that goes on with it runs, and one on it alone.
        let data = user_data(
            "[[keymaps]]\nkey = \"] shift\"\ncommand = \"down\"\n\n\
             [[keymaps]]\nkey = \"shift\"\ncommand = \"up\"\n",
        );
        let one = || shift(Code::ShiftLeft);
        let ran = ran_in_normal(&data, vec![bracket, one(), one()]);
        assert_eq!(ran, ["down", "up"]);
        cx.dispose();
    }

    /// A character typed with Option is a letter unless its key is bound with Option.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_character_of_option_is_a_shortcut_where_it_is_bound_as_one() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"] c\"\ncommand = \"down\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"alt+shift+i\"\ncommand = \"up\"\nmode = \"i\"\n",
        );
        let [reader, other] = [Mode::Normal, Mode::Insert].map(Focus::new);
        let is_letter =
            |press: &KeyPress| data.is_a_character(press, &reader, &other);
        let shifted = Modifiers::ALT | Modifiers::SHIFT;
        // On a German layout.
        let bracket = typing("]", Code::Digit6, "6", Modifiers::ALT);
        let euro = typing("€", Code::KeyE, "e", Modifiers::ALT);
        let bound = typing("ˆ", Code::KeyI, "i", shifted);
        assert!(is_letter(&bracket));
        assert!(is_letter(&euro), "bound to nothing");
        assert!(!is_letter(&bound));
        reader.expect_char.set(true);
        assert!(is_letter(&bound), "a character is waited for");
        cx.dispose();
    }

    #[test]
    fn a_non_latin_letter_runs_the_latin_binding_of_its_key() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"ctrl+a\"\ncommand = \"select_all\"\n\n\
             [[keymaps]]\nkey = \"j\"\ncommand = \"down\"\nmode = \"n\"\n",
        );
        // Russian KeyA types `ф` with Ctrl held; KeyJ types `о`.
        let russian_ctrl_a = typing("ф", Code::KeyA, "ф", Modifiers::CONTROL);
        let russian_j = typing("о", Code::KeyJ, "о", Modifiers::empty());
        assert_eq!(ran_in_normal(&data, vec![russian_ctrl_a]), ["select_all"]);
        assert_eq!(ran_in_normal(&data, vec![russian_j]), ["down"]);
        cx.dispose();
    }

    #[test]
    fn a_count_is_the_digit_a_press_types() {
        let cx = Scope::new();
        let data = modal_data("");
        let j = || typing("j", Code::KeyJ, "j", Modifiers::empty());
        // French Shift+Digit3 types `3`.
        let french_3 = typing("3", Code::Digit3, "\"", Modifiers::SHIFT);
        let normal = Focus::new(Mode::Normal);
        data.key_press_down(french_3, &normal);
        data.key_press_down(j(), &normal);
        assert_eq!(normal.ran.take(), ["down"]);
        assert_eq!(normal.counts.take(), [Some(3)]);

        let ctrl_3 = typing("3", Code::Digit3, "3", Modifiers::CONTROL);
        data.key_press_down(ctrl_3, &normal);
        data.key_press_down(j(), &normal);
        assert_eq!(normal.counts.take().last(), Some(&None));
        cx.dispose();
    }

    #[test]
    fn typing_a_non_latin_letter_runs_no_latin_binding() {
        let cx = Scope::new();
        let user =
            "[[keymaps]]\nkey = \"j k\"\ncommand = \"normal_mode\"\nmode = \"i\"\n";
        let data = modal_data(user);
        let insert = Focus::new(Mode::Insert);
        // Russian KeyJ types `о`, KeyK `л`.
        for press in [
            typing("о", Code::KeyJ, "о", Modifiers::empty()),
            typing("л", Code::KeyK, "л", Modifiers::empty()),
        ] {
            data.key_press_down(press, &insert);
        }
        assert_eq!(insert.ran.take(), Vec::<String>::new());
        assert_eq!(insert.text.take(), "ол");

        // Russian KeyF types `а` and runs `f`; then KeyA types the `ф` to find.
        let normal = Focus::new(Mode::Normal);
        data.key_press_down(
            typing("а", Code::KeyF, "а", Modifiers::empty()),
            &normal,
        );
        assert_eq!(normal.ran.take(), ["inline_find_right"]);
        normal.expect_char.set(true);
        data.key_press_down(
            typing("ф", Code::KeyA, "ф", Modifiers::empty()),
            &normal,
        );
        assert_eq!(normal.ran.take(), Vec::<String>::new());
        assert_eq!(normal.text.take(), "ф");
        cx.dispose();
    }

    #[test]
    fn a_focus_waiting_for_a_character_runs_only_bindings_with_modifiers() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"a\"\ncommand = \"down\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"ctrl+a\"\ncommand = \"select_all\"\nmode = \"n\"\n",
        );
        let normal = Focus::new(Mode::Normal);
        normal.expect_char.set(true);
        data.key_press_down(
            typing("a", Code::KeyA, "a", Modifiers::empty()),
            &normal,
        );
        assert_eq!(normal.ran.take(), Vec::<String>::new());
        assert_eq!(normal.text.take(), "a");
        data.key_press_down(
            typing("a", Code::KeyA, "a", Modifiers::CONTROL),
            &normal,
        );
        assert_eq!(normal.ran.take(), ["select_all"]);
        cx.dispose();
    }

    #[test]
    fn bopomofo_shift_a_runs_shift_a_and_not_a() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"shift+a\"\ncommand = \"save\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"a\"\ncommand = \"down\"\nmode = \"n\"\n",
        );
        // On macOS Bopomofo, KeyA's own character is `ㄇ` and Shift+KeyA types `A`.
        let shift_a = typing("A", Code::KeyA, "ㄇ", Modifiers::SHIFT);
        assert_eq!(ran_in_normal(&data, vec![shift_a]), ["save"]);
        cx.dispose();
    }

    #[test]
    fn a_binding_whose_when_is_false_does_not_run() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"ctrl+a\"\ncommand = \"select_all\"\nwhen = \"list_focus\"\n",
        );
        let ctrl_a = typing("a", Code::KeyA, "a", Modifiers::CONTROL);
        assert_eq!(ran_in_normal(&data, vec![ctrl_a]), Vec::<String>::new());
        cx.dispose();
    }

    #[test]
    fn a_later_binding_reached_by_the_typed_form_runs_first() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"shift+4\"\ncommand = \"save\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"$\"\ncommand = \"line_end\"\nmode = \"n\"\n",
        );
        let us_dollar = typing("$", Code::Digit4, "4", Modifiers::SHIFT);
        assert_eq!(ran_in_normal(&data, vec![us_dollar]), ["line_end"]);
        cx.dispose();
    }

    #[test]
    fn a_physical_key_binding_runs_on_its_key_in_any_layout() {
        let cx = Scope::new();
        // German Ctrl plus the Slash key types `-`, which defaults bind to zoom out.
        let user = "[[keymaps]]\nkey = \"ctrl+[Slash]\"\ncommand = \"toggle_line_comment\"\n";
        let german_ctrl_minus = typing("-", Code::Slash, "-", Modifiers::CONTROL);
        assert_eq!(
            ran_in_normal(&modal_data(user), vec![german_ctrl_minus]),
            ["toggle_line_comment"]
        );
        // French KeyQ types `a`.
        let data = user_data(
            "[[keymaps]]\nkey = \"[KeyQ]\"\ncommand = \"down\"\nmode = \"n\"\n",
        );
        let french_q = typing("a", Code::KeyQ, "a", Modifiers::empty());
        assert_eq!(ran_in_normal(&data, vec![french_q]), ["down"]);
        cx.dispose();
    }

    #[test]
    fn a_physical_and_a_character_binding_on_one_press_run_in_load_order() {
        let cx = Scope::new();
        let a = "[[keymaps]]\nkey = \"a\"\ncommand = \"save\"\nmode = \"n\"\n\n";
        let q =
            "[[keymaps]]\nkey = \"[KeyQ]\"\ncommand = \"down\"\nmode = \"n\"\n\n";
        // French KeyQ types `a`.
        let french_q = || typing("a", Code::KeyQ, "a", Modifiers::empty());
        for (user, later, earlier) in [
            (format!("{a}{q}"), "down", "save"),
            (format!("{q}{a}"), "save", "down"),
        ] {
            let data = user_data(&user);
            let normal = Focus::new(Mode::Normal);
            data.key_press_down(french_q(), &normal);
            assert_eq!(normal.ran.take(), [later], "{user}");
            normal.declines.borrow_mut().push(later);
            data.key_press_down(french_q(), &normal);
            assert_eq!(normal.ran.take(), [earlier], "{user}");
        }
        cx.dispose();
    }

    #[test]
    fn a_dead_key_runs_the_binding_of_its_character() {
        let cx = Scope::new();
        let unidentified = || Key::Named(NamedKey::Unidentified);
        let none = Modifiers::empty();
        let user = "[[keymaps]]\nkey = \"¨\"\ncommand = \"save\"\nmode = \"n\"\n\n\
                    [[keymaps]]\nkey = \"ctrl+^\"\ncommand = \"down\"\n";
        let data = modal_data(user);
        for (what, press, ran) in [
            (
                "de Backquote",
                dead(Code::Backquote, '^', unidentified(), none),
                "line_start_non_blank",
            ),
            (
                "fr BracketLeft",
                dead(Code::BracketLeft, '^', unidentified(), none),
                "line_start_non_blank",
            ),
            (
                "fr Shift+BracketLeft",
                dead(Code::BracketLeft, '¨', unidentified(), Modifiers::SHIFT),
                "save",
            ),
            (
                "us_intl Shift+Digit6",
                dead(Code::Digit6, '^', character("6"), Modifiers::SHIFT),
                "line_start_non_blank",
            ),
            (
                "de Ctrl+Backquote",
                dead(Code::Backquote, '^', unidentified(), Modifiers::CONTROL),
                "down",
            ),
        ] {
            assert_eq!(ran_in_normal(&data, vec![press]), [ran], "{what}");
        }
        cx.dispose();
    }

    #[test]
    fn a_binding_on_the_own_character_of_a_dead_key_still_runs() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"shift+6\"\ncommand = \"save\"\nmode = \"n\"\n",
        );
        let us_intl_shift_6 =
            dead(Code::Digit6, '^', character("6"), Modifiers::SHIFT);
        assert_eq!(ran_in_normal(&data, vec![us_intl_shift_6]), ["save"]);
        cx.dispose();
    }

    #[test]
    fn a_dead_press_that_matches_asks_once_to_clear_its_accent() {
        let cx = Scope::new();
        let unidentified = || Key::Named(NamedKey::Unidentified);
        let none = Modifiers::empty();
        let de_dead = || dead(Code::Backquote, '^', unidentified(), none);
        let g = || typing("g", Code::KeyG, "g", none);
        let binding = |key: &str| {
            format!(
                "[[keymaps]]\nkey = \"{key}\"\ncommand = \"save\"\nmode = \"n\"\n"
            )
        };
        for (what, data, presses, clears) in [
            ("completes ^", modal_data(""), vec![de_dead()], vec![true]),
            (
                "starts ^ x",
                modal_data(&binding("^ x")),
                vec![de_dead()],
                vec![true],
            ),
            (
                "ends g ^",
                modal_data(&binding("g ^")),
                vec![g(), de_dead()],
                vec![false, true],
            ),
            (
                "by position as `",
                by_position(user_data(&binding("`"))),
                vec![de_dead()],
                vec![true],
            ),
            (
                "with no character, by its code",
                user_data(&binding("[Backquote]")),
                vec![dead_without_char(Code::Backquote)],
                vec![true],
            ),
            (
                "matches nothing",
                user_data(&binding("x")),
                vec![de_dead()],
                vec![false],
            ),
            (
                "a named key that is not dead",
                user_data(&binding("end")),
                vec![key(
                    Key::Named(NamedKey::End),
                    Code::End,
                    Location::Standard,
                    Key::Named(NamedKey::End),
                    false,
                    none,
                )],
                vec![false],
            ),
        ] {
            let normal = Focus::new(Mode::Normal);
            let got: Vec<bool> = presses
                .into_iter()
                .map(|press| data.key_press_down(press, &normal).clears_dead_key())
                .collect();
            assert_eq!(got, clears, "{what}");
        }
        cx.dispose();
    }

    #[test]
    fn a_recorded_dead_key_sequence_runs_on_the_presses_that_recorded_it() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"[Backquote] e\"\ncommand = \"save\"\nmode = \"n\"\n",
        );
        let de_dead = dead(
            Code::Backquote,
            '^',
            Key::Named(NamedKey::Unidentified),
            Modifiers::empty(),
        );
        let e = typing("e", Code::KeyE, "e", Modifiers::empty());
        assert_eq!(ran_in_normal(&data, vec![de_dead, e]), ["save"]);
        cx.dispose();
    }

    /// `data` with `core.shortcuts-by-position` on, read as a config reload reads it.
    fn by_position(mut data: KeyPressData) -> KeyPressData {
        let mut config = crate::config::LapceConfig::default();
        config.core.shortcuts_by_position = true;
        config.core.modal = data.modal;
        data.read_settings(&config);
        data
    }

    #[test]
    fn by_position_a_press_matches_the_us_character_of_its_key() {
        let cx = Scope::new();
        let user = "[[keymaps]]\nkey = \"ctrl+/\"\ncommand = \"toggle_line_comment\"\n\n\
                    [[keymaps]]\nkey = \"y\"\ncommand = \"down\"\nmode = \"n\"\n\n\
                    [[keymaps]]\nkey = \"z\"\ncommand = \"save\"\nmode = \"n\"\n";
        let data = by_position(user_data(user));
        // German Ctrl plus the Slash key types `-`; German KeyY types `z`.
        let german_ctrl_minus = typing("-", Code::Slash, "-", Modifiers::CONTROL);
        let german_y = typing("z", Code::KeyY, "z", Modifiers::empty());
        assert_eq!(
            ran_in_normal(&data, vec![german_ctrl_minus]),
            ["toggle_line_comment"]
        );
        assert_eq!(ran_in_normal(&data, vec![german_y]), ["down"]);
        cx.dispose();
    }

    #[test]
    fn by_position_counts_read_the_us_digit_and_text_is_what_is_typed() {
        let cx = Scope::new();
        let data = by_position(modal_data(""));
        let normal = Focus::new(Mode::Normal);
        // French plain Digit3 types `"`.
        data.key_press_down(
            typing("\"", Code::Digit3, "\"", Modifiers::empty()),
            &normal,
        );
        data.key_press_down(
            typing("j", Code::KeyJ, "j", Modifiers::empty()),
            &normal,
        );
        assert_eq!(normal.ran.take(), ["down"]);
        assert_eq!(normal.counts.take(), [Some(3)]);
        // `f`, then French KeyQ, which types `a`, as the character to find.
        data.key_press_down(
            typing("f", Code::KeyF, "f", Modifiers::empty()),
            &normal,
        );
        assert_eq!(normal.ran.take(), ["inline_find_right"]);
        normal.expect_char.set(true);
        data.key_press_down(
            typing("a", Code::KeyQ, "a", Modifiers::empty()),
            &normal,
        );
        assert_eq!(normal.ran.take(), Vec::<String>::new());
        assert_eq!(normal.text.take(), "a");
        cx.dispose();
    }

    #[test]
    fn by_position_typing_runs_no_binding_by_position() {
        let cx = Scope::new();
        let user = "[[keymaps]]\nkey = \"j k\"\ncommand = \"normal_mode\"\nmode = \"i\"\n\n\
                    [[keymaps]]\nkey = \"ctrl+/\"\ncommand = \"toggle_line_comment\"\n\n\
                    [[keymaps]]\nkey = \"alt+y\"\ncommand = \"save\"\n\n\
                    [[keymaps]]\nkey = \"meta+y\"\ncommand = \"line_end\"\n";
        let data = by_position(modal_data(user));
        // Russian KeyJ and KeyK type `о` and `л`; Dvorak's type `h` and `t`.
        for (layout, j, k) in [("Russian", "о", "л"), ("Dvorak", "h", "t")] {
            let insert = Focus::new(Mode::Insert);
            for (c, code) in [(j, Code::KeyJ), (k, Code::KeyK)] {
                data.key_press_down(typing(c, code, c, Modifiers::empty()), &insert);
            }
            assert_eq!(insert.ran.take(), Vec::<String>::new(), "{layout}");
            assert_eq!(insert.text.take(), format!("{j}{k}"), "{layout}");
        }
        let russian_j = typing("о", Code::KeyJ, "о", Modifiers::empty());
        assert_eq!(ran_in_normal(&data, vec![russian_j]), ["down"]);
        let insert = Focus::new(Mode::Insert);
        data.key_press_down(
            typing("-", Code::Slash, "-", Modifiers::CONTROL),
            &insert,
        );
        assert_eq!(insert.ran.take(), ["toggle_line_comment"]);
        // German Alt+KeyY and Meta+KeyY type `z`; by position they are `alt+y` and `meta+y`.
        for (mods, command) in
            [(Modifiers::ALT, "save"), (Modifiers::META, "line_end")]
        {
            data.key_press_down(typing("z", Code::KeyY, "z", mods), &insert);
            assert_eq!(insert.ran.take(), [command], "{mods:?}");
        }
        cx.dispose();
    }

    #[test]
    fn changing_the_setting_changes_the_next_press() {
        let cx = Scope::new();
        let mut data = user_data(
            "[[keymaps]]\nkey = \"y\"\ncommand = \"down\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"z\"\ncommand = \"save\"\nmode = \"n\"\n",
        );
        // German KeyY types `z`.
        let german_y = || typing("z", Code::KeyY, "z", Modifiers::empty());
        assert_eq!(ran_in_normal(&data, vec![german_y()]), ["save"]);
        let mut config = crate::config::LapceConfig::default();
        config.core.shortcuts_by_position = true;
        config.core.modal = data.modal;
        data.read_settings(&config);
        assert_eq!(ran_in_normal(&data, vec![german_y()]), ["down"]);
        config.core.shortcuts_by_position = false;
        data.read_settings(&config);
        assert_eq!(ran_in_normal(&data, vec![german_y()]), ["save"]);
        cx.dispose();
    }

    #[test]
    fn the_setting_is_read_from_settings_by_its_name() {
        let defaults: toml::Table =
            toml::from_str(include_str!("../../defaults/settings.toml")).unwrap();
        assert_eq!(
            defaults["core"]["shortcuts-by-position"].as_bool(),
            Some(false)
        );
        let mut core = defaults["core"].as_table().unwrap().clone();
        core.insert("shortcuts-by-position".into(), true.into());
        let core: crate::config::core::CoreConfig = core.try_into().unwrap();
        assert!(core.shortcuts_by_position);
    }

    /// The keys a command is bound to, as keymap settings lists them.
    fn bound(data: &KeyPressData, command: &str) -> Vec<String> {
        data.command_keymaps
            .get(command)
            .into_iter()
            .flatten()
            .map(|k| {
                k.key
                    .iter()
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    #[test]
    fn unbinding_a_command_leaves_another_on_the_same_key() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"ctrl+k\"\ncommand = \"save\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"ctrl+k\"\ncommand = \"select_all\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"ctrl+k\"\ncommand = \"-select_all\"\nmode = \"n\"\n",
        );
        let ctrl_k = typing("k", Code::KeyK, "k", Modifiers::CONTROL);
        assert_eq!(ran_in_normal(&data, vec![ctrl_k]), ["save"]);
        assert_eq!(bound(&data, "save"), ["Ctrl+k"]);
        assert_eq!(bound(&data, "select_all"), Vec::<String>::new());
        cx.dispose();
    }

    #[test]
    fn unbinding_a_command_not_on_a_key_removes_nothing() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"ctrl+k\"\ncommand = \"save\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"ctrl+k\"\ncommand = \"-select_all\"\nmode = \"n\"\n",
        );
        let ctrl_k = typing("k", Code::KeyK, "k", Modifiers::CONTROL);
        assert_eq!(ran_in_normal(&data, vec![ctrl_k]), ["save"]);
        assert_eq!(bound(&data, "save"), ["Ctrl+k"]);
        cx.dispose();
    }

    #[test]
    fn unbinding_a_command_not_on_a_sequence_keeps_the_sequence() {
        let cx = Scope::new();
        let data = user_data(
            "[[keymaps]]\nkey = \"ctrl+k ctrl+j\"\ncommand = \"save\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"ctrl+k ctrl+j\"\ncommand = \"-select_all\"\nmode = \"n\"\n",
        );
        let ctrl = |c: &str, code| typing(c, code, c, Modifiers::CONTROL);
        let normal = Focus::new(Mode::Normal);
        let first = data.key_press_down(ctrl("k", Code::KeyK), &normal);
        assert_eq!(first.keymatch, super::KeymapMatch::Prefix);
        data.key_press_down(ctrl("j", Code::KeyJ), &normal);
        assert_eq!(normal.ran.take(), ["save"]);
        cx.dispose();
    }

    #[test]
    fn a_focus_waiting_for_a_character_takes_it_before_a_physical_binding() {
        let cx = Scope::new();
        let data = modal_data(
            "[[keymaps]]\nkey = \"[KeyQ]\"\ncommand = \"down\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"ctrl+[KeyQ]\"\ncommand = \"save\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"[F5]\"\ncommand = \"line_end\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"alt+[KeyQ]\"\ncommand = \"select_all\"\nmode = \"n\"\n\n\
             [[keymaps]]\nkey = \"meta+[KeyQ]\"\ncommand = \"up\"\nmode = \"n\"\n",
        );
        let normal = Focus::new(Mode::Normal);
        // While waiting, a press with Ctrl, Alt or Meta and a key with no character still match
        // by position.
        normal.expect_char.set(true);
        for mods in [Modifiers::CONTROL, Modifiers::ALT, Modifiers::META] {
            data.key_press_down(typing("q", Code::KeyQ, "q", mods), &normal);
        }
        let f5 = Key::Named(NamedKey::F5);
        data.key_press_down(
            key(
                f5.clone(),
                Code::F5,
                Location::Standard,
                f5,
                false,
                Modifiers::empty(),
            ),
            &normal,
        );
        normal.expect_char.set(false);
        assert_eq!(normal.ran.take(), ["save", "select_all", "up", "line_end"]);
        for (q, mods) in [("q", Modifiers::empty()), ("Q", Modifiers::SHIFT)] {
            data.key_press_down(
                typing("f", Code::KeyF, "f", Modifiers::empty()),
                &normal,
            );
            assert_eq!(normal.ran.take(), ["inline_find_right"]);
            normal.expect_char.set(true);
            data.key_press_down(typing(q, Code::KeyQ, "q", mods), &normal);
            normal.expect_char.set(false);
            assert_eq!(normal.ran.take(), Vec::<String>::new(), "{q}");
            assert_eq!(normal.text.take(), q);
        }
        data.key_press_down(
            typing("q", Code::KeyQ, "q", Modifiers::CONTROL),
            &normal,
        );
        assert_eq!(normal.ran.take(), ["save"]);
        cx.dispose();
    }

    #[test]
    fn saving_a_new_key_twice_leaves_one_user_entry() {
        let cx = Scope::new();
        let keys = |written: &str| KeyMapPress::parse(written).unwrap();
        let saved_on = |user: &str, key: &str| {
            modal_data(user).command_keymaps["save"]
                .iter()
                .find(|k| k.key == keys(key))
                .cloned()
                .unwrap()
        };
        let user_file = |array: &toml_edit::ArrayOfTables| {
            let mut doc = toml_edit::Document::new();
            doc.insert("keymaps", toml_edit::Item::ArrayOfTables(array.clone()));
            doc.to_string()
        };
        let mut array = toml_edit::ArrayOfTables::new();
        let default = saved_on("", "ctrl+s");
        KeyPressData::rebind(&mut array, &default, &keys("ctrl+e")).unwrap();
        let first = saved_on(&user_file(&array), "ctrl+e");
        KeyPressData::rebind(&mut array, &first, &keys("ctrl+r")).unwrap();
        let entries: Vec<_> = array
            .iter()
            .map(|t| {
                format!(
                    "{} {}",
                    t["key"].as_str().unwrap(),
                    t["command"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(entries, ["Ctrl+r save", "Ctrl+s -save"]);
        cx.dispose();
    }

    #[test]
    fn a_binding_in_the_old_form_still_runs_and_a_later_one_runs_first() {
        let cx = Scope::new();
        // German Shift+Period types `:`.
        let german_colon = || typing(":", Code::Period, ".", Modifiers::SHIFT);
        let user =
            "[[keymaps]]\nkey = \"shift+.\"\ncommand = \"save\"\nmode = \"n\"\n";
        assert_eq!(
            ran_in_normal(&modal_data(user), vec![german_colon()]),
            ["save"]
        );
        assert_eq!(
            ran_in_normal(&modal_data(""), vec![german_colon()]),
            ["palette.command"]
        );
        cx.dispose();
    }

    #[test]
    fn each_press_of_a_sequence_matches_in_either_form() {
        let cx = Scope::new();
        // US `]` then Shift+0, which types `)`.
        let presses = || {
            vec![
                typing("]", Code::BracketRight, "]", Modifiers::empty()),
                typing(")", Code::Digit0, "0", Modifiers::SHIFT),
            ]
        };
        let user =
            "[[keymaps]]\nkey = \"] shift+0\"\ncommand = \"save\"\nmode = \"n\"\n";
        assert_eq!(ran_in_normal(&modal_data(user), presses()), ["save"]);
        assert_eq!(
            ran_in_normal(&modal_data(""), presses()),
            ["next_unmatched_right_bracket"]
        );
        cx.dispose();
    }

    #[test]
    fn a_default_is_unbound_by_its_old_spelling() {
        let cx = Scope::new();
        let user = "[[keymaps]]\nkey = \"Shift+4\"\ncommand = \"-line_end\"\nmode = \"nv\"\n";
        let data = modal_data(user);
        let us_dollar = typing("$", Code::Digit4, "4", Modifiers::SHIFT);
        assert_eq!(ran_in_normal(&data, vec![us_dollar]), Vec::<String>::new());
        let dollar = KeyMapPress::parse("$").unwrap();
        assert!(
            data.command_keymaps["line_end"]
                .iter()
                .all(|k| k.key != dollar)
        );
        cx.dispose();
    }

    /// winit takes the Ctrl and Alt of AltGr away on Windows, and X11 reports none for it. On macOS
    /// Option types it, and is Alt.
    #[test]
    fn a_key_that_types_with_altgr_or_option_does_not_turn_review_on() {
        let is_macos = cfg!(target_os = "macos");
        let (keymaps, typing_with, command) = if is_macos {
            (DEFAULT_KEYMAPS_MACOS, Modifiers::ALT, Modifiers::META)
        } else {
            let altgr = Modifiers::ALT_GRAPH;
            (DEFAULT_KEYMAPS_NONMACOS, altgr, Modifiers::CONTROL)
        };
        let data = user_data(&[DEFAULT_KEYMAPS_COMMON, keymaps].concat());
        for (typed, modifiers, ran) in [
            ("\u{ae}", typing_with, ""),
            ("\u{ae}", Modifiers::empty(), ""),
            ("r", command | Modifiers::ALT, "toggle_review"),
        ] {
            let focus = Focus::new(Mode::Insert);
            let press = typing(typed, Code::KeyR, "r", modifiers);
            data.key_press_down(press, &focus);
            assert_eq!(focus.ran.take().join(" "), ran, "{modifiers:?}");
            let text = if ran.is_empty() { typed } else { "" };
            assert_eq!(focus.text.take(), text, "{modifiers:?}");
        }
    }

    /// The outcomes Lapce on its earlier floem gave for the same presses, in
    /// `key_resolution.txt`. Set `LAPCE_RECORD_KEY_RESOLUTION=1` to write them again.
    #[test]
    fn presses_resolve_as_recorded() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/keypress/key_resolution.txt"
        );
        let got = resolve_all();
        if std::env::var_os("LAPCE_RECORD_KEY_RESOLUTION").is_some() {
            assert!(
                !cfg!(target_os = "macos"),
                "record on Linux or Windows, where every row is a press"
            );
            std::fs::write(path, &got).unwrap();
        }
        let want = std::fs::read_to_string(path).unwrap();
        let want: String = want
            .lines()
            .filter(|line| {
                !(cfg!(target_os = "macos")
                    && line.starts_with("altgr_q_typing_at\t"))
            })
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(got, want);
    }
}
