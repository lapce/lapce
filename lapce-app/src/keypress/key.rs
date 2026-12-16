use floem::ui_events::{
    keyboard::{Code, Key},
    pointer::PointerButton,
};

#[derive(Clone, Debug)]
pub(crate) enum KeyInput {
    Keyboard {
        physical: Code,
        logical: Key,
        key_without_modifiers: Key,
        /// The character of a dead key press, when the platform gives one.
        dead_char: Option<char>,
        repeat: bool,
    },
    Pointer(PointerButton),
}
