//! Panics that are no fault of Lapce's, but the way that a library tells of an error.

use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
};

thread_local! {
    static IS_EXPECTED: Cell<bool> = const { Cell::new(false) };
}

/// Whether a panic of this thread is caught by [`or_error`], for a panic hook, which runs before.
pub fn is_expected() -> bool {
    IS_EXPECTED.get()
}

/// What `run` gives, or the words of its panic.
pub fn or_error<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    let before = IS_EXPECTED.replace(true);
    let caught = catch_unwind(AssertUnwindSafe(run));
    IS_EXPECTED.set(before);
    caught.map_err(|words| match words.downcast::<String>() {
        Ok(words) => *words,
        Err(words) => match words.downcast::<&str>() {
            Ok(words) => words.to_string(),
            Err(_) => "It panicked".to_string(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::{is_expected, or_error};

    #[test]
    fn a_panic_is_an_error_with_its_words() {
        assert_eq!(or_error(is_expected), Ok(true));
        assert!(!is_expected());
        let file = "a.txt";
        let words = or_error(|| panic!("no {file}")).map(|(): ()| ());
        assert_eq!(words, Err("no a.txt".to_string()));
        let words = or_error(|| panic!("none")).map(|(): ()| ());
        assert_eq!(words, Err("none".to_string()));
        assert!(!is_expected());
    }
}
