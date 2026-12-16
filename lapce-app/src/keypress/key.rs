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
        repeat: bool,
    },
    Pointer(PointerButton),
}
