use std::{ops::Range, path::PathBuf};

use lapce_core::line_ending::LineEnding;
use lapce_rpc::{
    dap_types::RunDebugConfig,
    source_control::{ReferenceKind, ReviewBase},
    terminal::TermId,
};
use lsp_types::SymbolKind;

use crate::{
    command::{LapceCommand, LapceWorkbenchCommand},
    debug::RunDebugMode,
    editor::location::EditorLocation,
    fuzzy::places_in,
    review::send_to::Terminal,
    workspace::{LapceWorkspace, SshHost},
};

#[derive(Clone, Debug, PartialEq)]
pub struct PaletteItem {
    pub content: PaletteItemContent,
    pub filter_text: String,
    pub score: u32,
    /// Where the letters found start in `filter_text`.
    pub indices: Vec<usize>,
}

impl PaletteItem {
    /// The terminal that it is.
    pub fn terminal(&self) -> Option<TermId> {
        match &self.content {
            PaletteItemContent::SendTo { terminal } => Some(terminal.term_id),
            _ => None,
        }
    }

    /// Whether it is a terminal that cannot be sent to.
    pub fn is_out(&self) -> bool {
        matches!(&self.content, PaletteItemContent::SendTo { terminal }
            if terminal.taker().is_err())
    }

    /// Where the letters found start in what the list shows of the item, and in the dim text
    /// behind that, if there is one.
    pub fn marks(&self) -> (Vec<usize>, Vec<usize>) {
        let parts = |first: usize, behind: Range<usize>| {
            let first = places_in(&self.indices, 0..first);
            (first, places_in(&self.indices, behind))
        };
        let len = self.filter_text.len();
        match &self.content {
            PaletteItemContent::File { path, .. }
            | PaletteItemContent::Reference { path, .. } => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let folder = path.parent().unwrap_or("".as_ref()).to_string_lossy();
                let name = len.saturating_sub(name.len())..len;
                (
                    places_in(&self.indices, name),
                    places_in(&self.indices, 0..folder.len()),
                )
            }
            PaletteItemContent::DocumentSymbol { name, .. } => {
                parts(name.len(), name.len()..len)
            }
            // Its path is shown, and is not searched.
            PaletteItemContent::WorkspaceSymbol { name, .. } => {
                parts(name.len(), 0..0)
            }
            PaletteItemContent::RunAndDebug { mode, config } => {
                let name = format!("{mode} {}", config.name).len();
                parts(name, name + 1..len)
            }
            PaletteItemContent::SendTo { terminal } => {
                let name = terminal.name().len();
                parts(name, name + 1..len)
            }
            PaletteItemContent::ConfirmFileChooserEntry { .. } => {
                let open = "Open ".len();
                let marks = self.indices.iter().map(|at| at + open).collect();
                (marks, Vec::new())
            }
            _ => (self.indices.clone(), Vec::new()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PaletteItemContent {
    PaletteHelp {
        cmd: LapceWorkbenchCommand,
    },
    File {
        path: PathBuf,
        full_path: PathBuf,
    },
    FileChooserEntry {
        path: PathBuf,
        full_path: PathBuf,
        is_dir: bool,
    },
    ConfirmFileChooserEntry {
        full_path: PathBuf,
    },
    Line {
        line: usize,
        content: String,
    },
    Command {
        cmd: LapceCommand,
    },
    Workspace {
        workspace: LapceWorkspace,
    },
    Reference {
        path: PathBuf,
        location: EditorLocation,
    },
    DocumentSymbol {
        kind: SymbolKind,
        name: String,
        range: lsp_types::Range,
        container_name: Option<String>,
    },
    WorkspaceSymbol {
        kind: SymbolKind,
        name: String,
        container_name: Option<String>,
        location: EditorLocation,
    },
    SshHost {
        host: SshHost,
    },
    #[cfg(windows)]
    WslHost {
        host: crate::workspace::WslHost,
    },
    RunAndDebug {
        mode: RunDebugMode,
        config: RunDebugConfig,
    },
    ColorTheme {
        name: String,
    },
    IconTheme {
        name: String,
    },
    Language {
        name: String,
    },
    LineEnding {
        kind: LineEnding,
    },
    SCMReference {
        name: String,
    },
    ReviewBase {
        base: ReviewBase,
        kind: Option<ReferenceKind>,
        /// What an automatic one comes to.
        automatic: Option<String>,
    },
    SendTo {
        terminal: Terminal,
    },
    TerminalProfile {
        name: String,
        profile: lapce_rpc::terminal::TerminalProfile,
    },
}

#[cfg(test)]
mod tests {
    use lsp_types::SymbolKind;

    use super::{PaletteItem, PaletteItemContent};
    use crate::{debug::RunDebugMode, editor::location::EditorLocation};

    /// The letters marked in what is shown of an item that is found by all of its text.
    fn marked(
        content: PaletteItemContent,
        filter_text: &str,
        shown: [&str; 2],
    ) -> [String; 2] {
        let item = PaletteItem {
            content,
            filter_text: filter_text.to_string(),
            score: 0,
            indices: filter_text.char_indices().map(|(at, _)| at).collect(),
        };
        let marks = item.marks();
        let letters = |text: &str, marks: Vec<usize>| {
            let letter = |at: usize| text[at..].chars().next().unwrap();
            marks.into_iter().map(letter).collect()
        };
        [letters(shown[0], marks.0), letters(shown[1], marks.1)]
    }

    #[test]
    fn the_letters_found_are_marked_where_they_are_shown() {
        let location = || EditorLocation {
            path: "src/a.rs".into(),
            position: None,
            scroll_offset: None,
            ignore_unconfirmed: false,
            same_editor_tab: false,
        };
        let file = |path: &str| PaletteItemContent::File {
            path: path.into(),
            full_path: path.into(),
        };
        let path = std::path::Path::new("\u{f6}/b").join("\u{4e2d}.rs");
        let text = path.to_string_lossy().into_owned();
        let shown = ["\u{4e2d}.rs", "\u{f6}/b"];
        assert_eq!(marked(file(&text), &text, shown), shown);
        assert_eq!(marked(file("a.rs"), "a.rs", ["a.rs", ""]), ["a.rs", ""]);

        let (name, of) = ("n\u{f6}", "of".to_string());
        let symbol = PaletteItemContent::DocumentSymbol {
            kind: SymbolKind::FUNCTION,
            name: name.to_string(),
            range: Default::default(),
            container_name: Some(of.clone()),
        };
        assert_eq!(marked(symbol, "n\u{f6}of", [name, &of]), [name, &of]);
        let symbol = PaletteItemContent::WorkspaceSymbol {
            kind: SymbolKind::FUNCTION,
            name: name.to_string(),
            container_name: Some(of),
            location: location(),
        };
        assert_eq!(marked(symbol, "n\u{f6}of", [name, "src/a.rs"]), [name, ""]);

        let run = PaletteItemContent::RunAndDebug {
            mode: RunDebugMode::Run,
            config: serde_json::from_str(r#"{"name": "app", "program": "cargo"}"#)
                .unwrap(),
        };
        let shown = ["Run app", "cargo run"];
        assert_eq!(marked(run, "Run app cargo run", shown), shown);
        let open = PaletteItemContent::ConfirmFileChooserEntry {
            full_path: "/home".into(),
        };
        assert_eq!(marked(open, "home", ["Open home", ""]), ["home", ""]);
    }
}
