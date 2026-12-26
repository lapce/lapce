//! How many rows the lines of an editor take, kept by what a line consists of.
//!
//! A line that has the same text and hints as one counted before has as many rows, so that an edit
//! or a new colour lays out no line but those it changed. Nothing has to be told of an edit, and
//! nothing is wrong when it is not. For another width the lines are broken anew, which takes a
//! small part of the time that shaping their letters does.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use floem::{
    reactive::{SignalGet, SignalWith},
    views::editor::{
        Editor,
        layout::TextLayoutLine,
        phantom_text::PhantomTextLine,
        text::WrapMethod,
        visual_line::{ConfigId, ResolvedWrap},
    },
};
use lapce_core::buffer::rope_text::RopeText;

/// Where a layout breaks a line that is not wrapped: a line break, which a hint can have, and
/// Unicode's line and paragraph separators.
const BREAKS: [char; 3] = ['\n', '\u{2028}', '\u{2029}'];

/// The lines that were asked for in the last pass, and in the one under way.
#[derive(Default)]
pub struct Counts {
    /// What the shape of all lines hangs on: the config with its fonts and tabs, and whether they
    /// are wrapped.
    of: Option<(ConfigId, bool)>,
    /// The width at which floem wraps a line.
    width: f32,
    before: HashMap<u64, Line>,
    now: HashMap<u64, Line>,
}

struct Line {
    layout: Arc<TextLayoutLine>,
    width: f32,
    rows: usize,
}

impl Counts {
    /// Begins to count lines wrapped at `wrap`. What the last pass did not ask for goes.
    pub fn begin(&mut self, editor: &Editor, wrap: ResolvedWrap) {
        self.width = match editor.es.with_untracked(|style| style.wrap_method()) {
            WrapMethod::WrapWidth { width } => width,
            _ => editor.viewport.get_untracked().width() as f32,
        };
        let of = Some((editor.config_id(), wrap != ResolvedWrap::None));
        self.before = std::mem::take(&mut self.now);
        if self.of != of {
            self.of = of;
            self.before.clear();
        }
    }

    /// The rows of `line`, which is laid out if none like it has been.
    pub fn rows(&mut self, editor: &Editor, line: usize) -> usize {
        let hints = editor.phantom_text(line);
        let is_wrapped = self.of.is_some_and(|(_, is_wrapped)| is_wrapped);
        let text = editor.rope_text();
        let text = text.line_content(line);
        let own_break =
            |text: &str| text.trim_end_matches(['\r', '\n']).contains(BREAKS);
        let breaks = || {
            own_break(&text)
                || hints.text.iter().any(|hint| hint.text.contains(BREAKS))
        };
        if !is_wrapped && !breaks() {
            return 1;
        }
        let key = key(&text, &hints);
        if let Some(line) = self.now.get(&key) {
            return line.rows;
        }
        let known = self.before.remove(&key);
        let known = known.and_then(|known| known.at(is_wrapped, self.width));
        let counted = known.unwrap_or_else(|| {
            // Without telling of the layout: what is made of it here is all there is to do.
            let layout = editor.text_layout_trigger(line, false);
            Line {
                rows: layout.line_count(),
                width: self.width,
                layout,
            }
        });
        self.now.entry(key).or_insert(counted).rows
    }
}

impl Line {
    /// The line at `width`, unless its layout is also in use elsewhere.
    fn at(mut self, is_wrapped: bool, width: f32) -> Option<Line> {
        if is_wrapped && self.width != width {
            let layout = Arc::get_mut(&mut self.layout)?;
            layout.text.set_size(width, f32::MAX);
            self.rows = layout.line_count();
            self.width = width;
        }
        Some(self)
    }
}

/// Lines with one key have the same shape. Two that differ and have one by chance would show a
/// line at a wrong height until it is edited.
fn key(text: &str, hints: &PhantomTextLine) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    for hint in &hints.text {
        (hint.col, &hint.text, hint.font_size).hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use floem::headless::TestRoot;
    use floem::{
        kurbo::Rect,
        prelude::SignalUpdate,
        reactive::Scope,
        views::editor::{text::SimpleStyling, text_document::TextDocument},
    };

    use super::*;

    const LINES: usize = 60;

    fn editor(cx: Scope) -> Editor {
        let line = |n: usize| match n % 4 {
            0 => format!("{n} {}\n", "words that go on and on ".repeat(n)),
            1 => format!("\t\t{n}\t{}\n", "of a line\t".repeat(8)),
            2 => format!("{}{n}{}\n", " ".repeat(20), "x".repeat(60)),
            _ => format!("{n}\n"),
        };
        let text: String = (0..LINES).map(line).collect();
        let doc = Rc::new(TextDocument::new(cx, text));
        Editor::new(cx, doc, Rc::new(SimpleStyling::new()), false)
    }

    fn set_width(editor: &Editor, width: f64) -> ResolvedWrap {
        editor.viewport.set(Rect::new(0.0, 0.0, width, 400.0));
        let wrap = ResolvedWrap::Width(width as f32);
        editor.lines().set_wrap(wrap);
        wrap
    }

    #[test]
    fn a_kept_line_has_as_many_rows_as_one_laid_out_anew() {
        let _root = TestRoot::new();
        let cx = Scope::new();
        let (kept, anew) = (editor(cx), editor(cx));
        let mut counts = Counts::default();
        let mut most = 0;
        for width in [600.0, 300.0, 299.5, 150.0, 1200.0, 300.0, 640.0, 600.0] {
            let wrap = set_width(&kept, width);
            set_width(&anew, width);
            anew.lines().clear_unchanged();
            counts.begin(&kept, wrap);
            for line in 0..=kept.last_line() {
                let rows = anew.text_layout_trigger(line, false).line_count();
                assert_eq!(counts.rows(&kept, line), rows, "line {line}, {width}");
                most = most.max(rows);
            }
        }
        assert!(most > 10, "some lines are wrapped");
    }

    #[test]
    fn another_font_size_counts_all_lines_anew() {
        let _root = TestRoot::new();
        let editor = editor(Scope::new());
        let mut counts = Counts::default();
        let wrap = set_width(&editor, 300.0);
        counts.begin(&editor, wrap);
        let small = counts.rows(&editor, 40);
        let styling = SimpleStyling::builder().font_size(32).build();
        editor.update_styling(Rc::new(styling));
        editor.floem_style_id.update(|id| *id += 1);
        counts.begin(&editor, set_width(&editor, 300.0));
        let large = counts.rows(&editor, 40);
        assert!(large > small, "{small} rows, and {large} of large letters");
        editor.lines().clear_unchanged();
        assert_eq!(large, editor.text_layout_trigger(40, false).line_count());
    }

    #[test]
    fn what_a_pass_does_not_ask_for_goes() {
        let _root = TestRoot::new();
        let editor = editor(Scope::new());
        let mut counts = Counts::default();
        for width in 300..340 {
            let wrap = set_width(&editor, width as f64);
            counts.begin(&editor, wrap);
            for line in 0..LINES {
                counts.rows(&editor, line);
            }
            assert_eq!(counts.now.len(), LINES);
            assert!(counts.before.is_empty());
        }
        let wrap = set_width(&editor, 300.0);
        counts.begin(&editor, wrap);
        counts.rows(&editor, 7);
        counts.begin(&editor, wrap);
        assert_eq!(counts.before.len(), 1);
    }
}
