//! What a fuzzy search finds, as places in the text. The matcher counts letters.

use std::ops::Range;

use nucleo::Utf32Str;

/// The letters of a text as the matcher takes them, and where each one starts.
#[derive(Default)]
pub struct Letters {
    letters: Vec<char>,
    starts: Vec<usize>,
}

impl Letters {
    /// The text for the matcher. [`Utf32Str::new`] counts a letter and what is joined to it as
    /// one, and does not say where it starts.
    pub fn of<'a>(&'a mut self, text: &'a str) -> Utf32Str<'a> {
        self.letters.clear();
        self.starts.clear();
        if text.is_ascii() {
            return Utf32Str::Ascii(text.as_bytes());
        }
        for (start, letter) in text.char_indices() {
            self.letters.push(letter);
            self.starts.push(start);
        }
        Utf32Str::Unicode(&self.letters)
    }

    /// Where the letters found in the last text start in it.
    pub fn places(&self, found: &[u32]) -> Vec<usize> {
        let place = |&letter: &u32| {
            let letter = letter as usize;
            self.starts.get(letter).copied().unwrap_or(letter)
        };
        found.iter().map(place).collect()
    }
}

/// The places within `part` of a text, from its start.
pub fn places_in(places: &[usize], part: Range<usize>) -> Vec<usize> {
    places
        .iter()
        .filter(|place| part.contains(*place))
        .map(|place| place - part.start)
        .collect()
}
