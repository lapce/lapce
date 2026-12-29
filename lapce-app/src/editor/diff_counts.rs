//! How many rows the lines of an editor take, kept by what a line consists of.
//!
//! A line that has the same text and hints as one counted before has as many rows, so that an edit
//! or a new colour lays out no line but those it changed. Nothing has to be told of an edit, and
//! nothing is wrong when it is not. For another width the lines are broken anew, which takes a
//! small part of the time that shaping their letters does.
//!
//! Most lines of code need no layout at all: a line of ASCII has one row if it would even with
//! each letter as wide as the widest.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::RangeInclusive,
    sync::Arc,
};

use floem::{
    text::{Attrs, AttrsList, TextLayout},
    views::editor::{
        Editor,
        layout::TextLayoutLine,
        phantom_text::PhantomTextLine,
        visual_line::{ConfigId, ResolvedWrap},
    },
};
use lapce_core::buffer::rope_text::RopeText;

/// Where a layout breaks a line that is not wrapped: a line break, which a hint can have, and
/// Unicode's line and paragraph separators.
const BREAKS: [char; 3] = ['\n', '\u{2028}', '\u{2029}'];

/// The letters of ASCII, with the space.
const PRINTED: RangeInclusive<u8> = b' '..=b'~';

/// Room for what the places of the letters of a line are rounded by.
const ROUNDING: f32 = 1.0;

/// The lines that were asked for in the last pass, and in the one under way.
#[derive(Default)]
pub struct Counts {
    /// What the shape of all lines hangs on: the config with its fonts and tabs, and whether they
    /// are wrapped.
    of: Option<(ConfigId, bool)>,
    /// The width at which floem wraps a line.
    width: f32,
    /// The width of the widest letter of ASCII, once a line has asked for it.
    widest: Option<f32>,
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
        self.width = match wrap {
            ResolvedWrap::Width(width) => width,
            _ => 0.0,
        };
        let of = Some((editor.config_id(), wrap != ResolvedWrap::None));
        self.before = std::mem::take(&mut self.now);
        if self.of != of {
            self.of = of;
            self.before.clear();
            self.widest = None;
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
        if hints.text.is_empty() && self.fits(editor, &text) {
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

    /// Whether `text` surely has one row. One that has may be denied it, as when it has a tab.
    fn fits(&mut self, editor: &Editor, text: &str) -> bool {
        // floem lays out a space for each letter of the line break.
        let room = ((self.width - ROUNDING) / self.widest(editor)) as usize;
        let line = text.strip_suffix('\n').unwrap_or(text);
        let line = line.strip_suffix('\r').unwrap_or(line);
        text.len() <= room && line.bytes().all(|byte| PRINTED.contains(&byte))
    }

    fn widest(&mut self, editor: &Editor) -> f32 {
        *self.widest.get_or_insert_with(|| {
            let (id, style) = (editor.id(), editor.style());
            let family = style.font_family(id, 0);
            let attrs = Attrs::new()
                .family(&family)
                .font_size(style.font_size(id, 0) as f32);
            // Each on a line of its own, so that no two are drawn as one.
            let letters: Vec<_> =
                PRINTED.map(|byte| char::from(byte).to_string()).collect();
            let letters = letters.join("\n");
            let layout =
                TextLayout::new_with_text(&letters, AttrsList::new(attrs), None);
            layout.size().width as f32
        })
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
        text::FamilyOwned,
        views::editor::{
            text::{Preedit, SimpleStyling},
            text_document::TextDocument,
        },
    };

    use super::{super::diff::resolved_wrap, *};

    const LINES: usize = 60;

    fn editor(cx: Scope) -> Editor {
        let line = |n: usize| match n % 4 {
            0 => format!("{n} {}\n", "words that go on and on ".repeat(n)),
            1 => format!("\t\t{n}\t{}\n", "of a line\t".repeat(8)),
            2 => format!("{}{n}{}\n", " ".repeat(20), "x".repeat(60)),
            _ => format!("{n}\n"),
        };
        let text: String = (0..LINES).map(line).collect();
        editor_of(cx, text, SimpleStyling::new())
    }

    fn editor_of(cx: Scope, text: String, styling: SimpleStyling) -> Editor {
        let doc = Rc::new(TextDocument::new(cx, text));
        Editor::new(cx, doc, Rc::new(styling), false)
    }

    fn set_width(editor: &Editor, width: f64) -> ResolvedWrap {
        editor.viewport.set(Rect::new(0.0, 0.0, width, 400.0));
        let wrap = resolved_wrap(editor);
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
        for width in [
            600.0, 300.0, 299.5, 150.0, 60.0, 1200.0, 300.0, 640.0, 600.0,
        ] {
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

    /// Lines of many lengths: of ASCII, with the widest letters and with those that some fonts
    /// draw as one, with tabs and with other letters.
    fn many_lines() -> Vec<String> {
        let mut lines: Vec<_> = (0..60).map(|n| "W".repeat(n)).collect();
        for part in [
            "a != b -> c ",
            "fi fl AV To ",
            "if x { y(); } ",
            "\tz",
            "\u{e9}t\u{e9} ",
            "\u{6f22}\u{5b57}",
            // Wider than its three bytes would be.
            "\u{fdfd}",
            " ",
            "@%",
        ] {
            lines.extend([1, 2, 3, 5, 8, 13, 21, 39].map(|n| part.repeat(n)));
        }
        lines
    }

    #[test]
    fn a_line_has_as_many_rows_as_its_layout_in_any_font_and_at_any_width() {
        let _root = TestRoot::new();
        let families = [
            FamilyOwned::SansSerif,
            FamilyOwned::Serif,
            FamilyOwned::Monospace,
            FamilyOwned::Cursive,
        ];
        let lines = many_lines();
        for (family, size, end) in families
            .into_iter()
            .flat_map(|family| [(family.clone(), 13, "\n"), (family, 22, "\r\n")])
        {
            let cx = Scope::new();
            let text = lines.iter().map(|line| format!("{line}{end}")).collect();
            let mut styling = SimpleStyling::builder();
            let styling = styling.font_size(size).font_family(vec![family.clone()]);
            let editor = editor_of(cx, text, styling.build());
            let mut counts = Counts::default();
            for width in [100.0, 137.0, 251.5, 400.0, 803.0] {
                let wrap = set_width(&editor, width);
                counts.begin(&editor, wrap);
                let rows: Vec<_> = (0..lines.len())
                    .map(|line| counts.rows(&editor, line))
                    .collect();
                let without = lines.len() - counts.now.len();
                assert!(width < 800.0 || without > 30, "{without} without a layout");
                editor.lines().clear_unchanged();
                for (line, rows) in rows.into_iter().enumerate() {
                    let laid_out = editor.text_layout_trigger(line, false);
                    let what = &lines[line];
                    assert_eq!(
                        rows,
                        laid_out.line_count(),
                        "{what:?}, {family:?} of {size}, {width}"
                    );
                }
            }
            cx.dispose();
        }
    }

    #[test]
    fn a_hint_in_a_short_line_counts() {
        let _root = TestRoot::new();
        let text = "let x = 1;\n".to_string();
        let editor = editor_of(Scope::new(), text, SimpleStyling::new());
        let mut counts = Counts::default();
        let mut count = || {
            let wrap = set_width(&editor, 300.0);
            counts.begin(&editor, wrap);
            counts.rows(&editor, 0)
        };
        assert_eq!(count(), 1);
        let hint = Preedit {
            text: "of a type with a long name ".repeat(5),
            cursor: None,
            offset: 5,
        };
        editor.doc().preedit().preedit.set(Some(hint));
        let rows = count();
        editor.lines().clear_unchanged();
        assert_eq!(rows, editor.text_layout_trigger(0, false).line_count());
        assert!(rows > 1);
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
    fn a_line_that_fitted_does_not_in_a_larger_font() {
        let _root = TestRoot::new();
        let text = "let a = b(1);\n".to_string();
        let editor = editor_of(Scope::new(), text, SimpleStyling::new());
        let mut counts = Counts::default();
        let mut count = || {
            counts.begin(&editor, set_width(&editor, 300.0));
            let rows = counts.rows(&editor, 0);
            (rows, counts.now.len())
        };
        assert_eq!(count(), (1, 0), "without a layout");
        let styling = SimpleStyling::builder().font_size(90).build();
        editor.update_styling(Rc::new(styling));
        editor.floem_style_id.update(|id| *id += 1);
        let (rows, laid_out) = count();
        assert!(rows > 1 && laid_out == 1, "{rows} rows");
    }

    #[test]
    fn what_a_pass_does_not_ask_for_goes() {
        let _root = TestRoot::new();
        // A line with a tab is always laid out.
        let text = (0..LINES).map(|n| format!("{n}\t\n")).collect();
        let editor = editor_of(Scope::new(), text, SimpleStyling::new());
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
