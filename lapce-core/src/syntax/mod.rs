/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 *
 * Much of the code in this file is modified from [helix](https://github.com/helix-editor/helix)'s implementation of their syntax highlighting, which is under the MPL.
 */

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque, hash_map::Entry},
    hash::{Hash, Hasher},
    mem,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use ahash::RandomState;
use floem_editor_core::util::matching_bracket_general;
use floem_rope::{
    Interval, Rope,
    spans::{Spans, SpansBuilder},
};
use hashbrown::raw::RawTable;
use itertools::Itertools;
use lapce_rpc::style::{LineStyle, Style};
use slotmap::{DefaultKey as LayerId, HopSlotMap};
use thiserror::Error;
use tree_sitter::{Node, Parser, Point, QueryCursor, Tree};

use self::{
    edit::SyntaxEdit,
    highlight::{
        Highlight, HighlightConfiguration, HighlightEvent, HighlightIter,
        HighlightIterLayer, IncludedChildren, LocalScope, get_highlight_config,
        intersect_ranges,
    },
    util::RopeProvider,
};
use crate::{
    buffer::{Buffer, rope_text::RopeText},
    language::{self, LapceLanguage},
    lens::{Lens, LensBuilder},
    style::SCOPES,
    syntax::highlight::InjectionLanguageMarker,
};
pub mod edit;
pub mod highlight;
pub mod parses;
pub mod util;

const TREE_SITTER_MATCH_LIMIT: u32 = 256;

// Uses significant portions Helix's implementation, and on tree-sitter's highlighter implementation

pub struct TsParser {
    parser: tree_sitter::Parser,
    pub cursors: Vec<QueryCursor>,
}

thread_local! {
    pub static PARSER: RefCell<TsParser> = RefCell::new(TsParser {
        parser: Parser::new(),
        cursors: Vec::new(),
    });
}

fn is_cancelled(flag: &AtomicUsize) -> bool {
    flag.load(Ordering::Relaxed) != 0
}

/// Represents the reason why syntax highlighting failed.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("Cancelled")]
    Cancelled,
    #[error("The parse took too long")]
    TimedOut,
    #[error("Invalid ranges")]
    InvalidRanges,
    #[error("Invalid language")]
    InvalidLanguage,
    #[error("Unknown error")]
    Unknown,
}

#[derive(Clone, Debug)]
pub enum NodeType {
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    LeftCurly,
    RightCurly,
    Pair,
    Code,
    Dummy,
}

#[derive(Clone, Debug)]
pub enum BracketParserMode {
    Parsing,
    NoParsing,
}

#[derive(Clone, Debug)]
pub struct ASTNode {
    pub tt: NodeType,
    pub len: usize,
    pub children: Vec<ASTNode>,
    pub level: usize,
}

impl ASTNode {
    pub fn new() -> Self {
        Self {
            tt: NodeType::Dummy,
            len: 0,
            children: vec![],
            level: 0,
        }
    }

    pub fn new_with_type(tt: NodeType, len: usize) -> Self {
        Self {
            tt,
            len,
            children: vec![],
            level: 0,
        }
    }
}

impl Default for ASTNode {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug)]
pub struct BracketParser {
    pub code: Vec<char>,
    pub cur: usize,
    pub ast: ASTNode,
    bracket_set: HashMap<char, ASTNode>,
    pub bracket_pos: HashMap<usize, Vec<LineStyle>>,
    mode: BracketParserMode,
    noparsing_token: Vec<char>,
    pub active: bool,
    pub limit: u64,
}

impl BracketParser {
    pub fn new(code: String, active: bool, limit: u64) -> Self {
        Self {
            code: code.chars().collect(),
            cur: 0,
            ast: ASTNode::new(),
            bracket_set: HashMap::from([
                ('(', ASTNode::new_with_type(NodeType::LeftParen, 1)),
                (')', ASTNode::new_with_type(NodeType::RightParen, 1)),
                ('{', ASTNode::new_with_type(NodeType::LeftCurly, 1)),
                ('}', ASTNode::new_with_type(NodeType::RightCurly, 1)),
                ('[', ASTNode::new_with_type(NodeType::LeftBracket, 1)),
                (']', ASTNode::new_with_type(NodeType::RightBracket, 1)),
            ]),
            bracket_pos: HashMap::new(),
            mode: BracketParserMode::Parsing,
            noparsing_token: vec!['\'', '"', '`'],
            active,
            limit,
        }
    }

    /*pub fn enable(&self) {
        *(self.active.borrow_mut()) = true;
    }

    pub fn disable(&self) {
        *(self.active.borrow_mut()) = false;
    }*/

    pub fn update_code(
        &mut self,
        code: String,
        buffer: &Buffer,
        syntax: Option<&Syntax>,
    ) {
        let palette = vec![
            "bracket.color.1".to_string(),
            "bracket.color.2".to_string(),
            "bracket.color.3".to_string(),
        ];
        if self.active
            && code
                .chars()
                .fold(0, |i, c| if c == '\n' { i + 1 } else { i })
                < self.limit as usize
        {
            self.bracket_pos = HashMap::new();
            if let Some(syntax) = syntax {
                if let Some(layers) = &syntax.layers {
                    if let Some(tree) = layers.try_tree() {
                        let mut walk_cursor = tree.walk();
                        let mut bracket_pos: HashMap<usize, Vec<LineStyle>> =
                            HashMap::new();
                        language::walk_tree_bracket_ast(
                            &mut walk_cursor,
                            &mut 0,
                            &mut 0,
                            &mut bracket_pos,
                            &palette,
                        );
                        self.bracket_pos = bracket_pos;
                    }
                }
            } else {
                self.code = code.chars().collect();
                self.cur = 0;
                self.parse();
                let mut pos_vec = vec![];
                Self::highlight_pos(
                    &self.ast,
                    &mut pos_vec,
                    &mut 0usize,
                    &mut 0usize,
                    &palette,
                );
                if buffer.is_empty() {
                    return;
                }
                for (offset, color) in pos_vec.iter() {
                    let (line, col) = buffer.offset_to_line_col(*offset);
                    let line_style = LineStyle {
                        start: col,
                        end: col + 1,
                        style: Style {
                            fg_color: Some(color.clone()),
                        },
                    };
                    match self.bracket_pos.entry(line) {
                        Entry::Vacant(v) => _ = v.insert(vec![line_style.clone()]),
                        Entry::Occupied(mut o) => {
                            o.get_mut().push(line_style.clone())
                        }
                    }
                }
            }
        } else {
            self.bracket_pos = HashMap::new();
        }
    }

    fn is_left(c: &char) -> bool {
        if *c == '(' || *c == '{' || *c == '[' {
            return true;
        }
        false
    }

    fn parse(&mut self) {
        let new_ast = &mut ASTNode::new();
        self.parse_bracket(0, new_ast);
        self.ast = new_ast.clone();
        Self::patch_len(&mut self.ast);
        self.cur = 0;
    }

    fn parse_bracket(&mut self, level: usize, parent_node: &mut ASTNode) {
        let mut counter = 0usize;
        while self.cur < self.code.len() {
            if self.noparsing_token.contains(&self.code[self.cur]) {
                if matches!(self.mode, BracketParserMode::Parsing) {
                    self.mode = BracketParserMode::NoParsing;
                } else {
                    self.mode = BracketParserMode::Parsing;
                }
            }
            if self.bracket_set.contains_key(&self.code[self.cur])
                && matches!(self.mode, BracketParserMode::Parsing)
            {
                if Self::is_left(&self.code[self.cur]) {
                    let code_node = ASTNode::new_with_type(NodeType::Code, counter);
                    let left_node =
                        self.bracket_set.get(&self.code[self.cur]).unwrap().clone();
                    let mut pair_node =
                        ASTNode::new_with_type(NodeType::Pair, counter + 1);
                    pair_node.level = level;
                    pair_node.children.push(code_node);
                    pair_node.children.push(left_node);
                    self.cur += 1;
                    self.parse_bracket(level + 1, &mut pair_node);
                    parent_node.children.push(pair_node.clone());
                    counter = 0;
                } else if level <= parent_node.level {
                    let code_node = ASTNode::new_with_type(NodeType::Code, counter);
                    let right_node =
                        self.bracket_set.get(&self.code[self.cur]).unwrap().clone();
                    parent_node.children.push(code_node);
                    parent_node.children.push(right_node);
                    let parent_len = parent_node.len;
                    parent_node.len = parent_len + counter + 1;
                    counter = 0;
                    self.cur += 1;
                } else {
                    let code_node = ASTNode::new_with_type(NodeType::Code, counter);
                    let right_node =
                        self.bracket_set.get(&self.code[self.cur]).unwrap().clone();
                    parent_node.children.push(code_node);
                    parent_node.children.push(right_node);
                    let parent_len = parent_node.len;
                    parent_node.len = parent_len + counter + 1;
                    self.cur += 1;
                    return;
                }
            } else {
                counter += self.code[self.cur].len_utf8();
                self.cur += 1;
            }
        }
    }

    fn patch_len(ast: &mut ASTNode) {
        if !ast.children.is_empty() {
            let mut len = 0usize;
            for n in ast.children.iter_mut() {
                match n.tt {
                    NodeType::LeftCurly => len += 1,
                    NodeType::RightCurly => len += 1,
                    NodeType::LeftParen => len += 1,
                    NodeType::RightParen => len += 1,
                    NodeType::LeftBracket => len += 1,
                    NodeType::RightBracket => len += 1,
                    NodeType::Code => len += n.len,
                    NodeType::Pair => {
                        Self::patch_len(n);
                        len += n.len;
                    }
                    _ => break,
                }
            }
            ast.len = len;
        }
    }

    fn highlight_pos(
        ast: &ASTNode,
        pos_vec: &mut Vec<(usize, String)>,
        index: &mut usize,
        level: &mut usize,
        palette: &Vec<String>,
    ) {
        if !ast.children.is_empty() {
            for n in ast.children.iter() {
                match n.tt {
                    NodeType::LeftCurly
                    | NodeType::LeftParen
                    | NodeType::LeftBracket => {
                        pos_vec
                            .push((*index, palette[*level % palette.len()].clone()));
                        *level += 1;
                        *index += 1;
                    }
                    NodeType::RightCurly
                    | NodeType::RightParen
                    | NodeType::RightBracket => {
                        let (new_level, overflow) = (*level).overflowing_sub(1);
                        if overflow {
                            pos_vec.push((*index, "bracket.unpaired".to_string()));
                        } else {
                            *level = new_level;
                            pos_vec.push((
                                *index,
                                palette[*level % palette.len()].clone(),
                            ));
                        }
                        *index += 1;
                    }
                    NodeType::Code => *index += n.len,
                    NodeType::Pair => {
                        Self::highlight_pos(n, pos_vec, index, level, palette)
                    }
                    _ => break,
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct LanguageLayer {
    // mode
    // grammar
    pub config: Arc<HighlightConfiguration>,
    pub(crate) tree: Option<Tree>,
    pub ranges: Vec<tree_sitter::Range>,
    pub depth: usize,
    _parent: Option<LayerId>,
    rev: u64,
}

/// This PartialEq implementation only checks if that
/// two layers are theoretically identical (meaning they highlight the same text range with the same language).
/// It does not check whether the layers have the same internal treesitter
/// state.
impl PartialEq for LanguageLayer {
    fn eq(&self, other: &Self) -> bool {
        self.depth == other.depth
            && self.config.language == other.config.language
            && self.ranges == other.ranges
    }
}

/// Hash implementation belongs to PartialEq implementation above.
/// See its documentation for details.
impl Hash for LanguageLayer {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.depth.hash(state);
        self.config.language.hash(state);
        self.ranges.hash(state);
    }
}

impl LanguageLayer {
    pub fn try_tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    fn parse(
        &mut self,
        parser: &mut Parser,
        source: &Rope,
        had_edits: bool,
        cancellation_flag: &AtomicUsize,
    ) -> Result<(), Error> {
        parser
            .set_included_ranges(&self.ranges)
            .map_err(|_| Error::InvalidRanges)?;

        parser
            .set_language(&self.config.language)
            .map_err(|_| Error::InvalidLanguage)?;

        unsafe { parser.set_cancellation_flag(Some(cancellation_flag)) };
        let tree = parser
            .parse_with(
                &mut |byte, _| util::bytes_from(source, byte),
                had_edits.then_some(()).and(self.tree.as_ref()),
            )
            .ok_or_else(|| match is_cancelled(cancellation_flag) {
                true => Error::Cancelled,
                false => Error::TimedOut,
            })?;
        self.tree = Some(tree);
        Ok(())
    }
}

#[derive(Clone)]
pub struct SyntaxLayers {
    layers: HopSlotMap<LayerId, LanguageLayer>,
    root: LayerId,
    /// How long the parse of one layer can take.
    limit: Duration,
}
impl SyntaxLayers {
    pub fn new_empty(config: Arc<HighlightConfiguration>) -> SyntaxLayers {
        Self::new(None, config)
    }

    pub fn new(
        source: Option<&Rope>,
        config: Arc<HighlightConfiguration>,
    ) -> SyntaxLayers {
        let root_layer = LanguageLayer {
            tree: None,
            config,
            depth: 0,
            ranges: vec![tree_sitter::Range {
                start_byte: 0,
                end_byte: usize::MAX,
                start_point: Point::new(0, 0),
                end_point: Point::new(usize::MAX, usize::MAX),
            }],
            _parent: None,
            rev: 0,
        };

        let mut layers = HopSlotMap::default();
        let root = layers.insert(root_layer);

        let mut syntax = SyntaxLayers {
            root,
            layers,
            limit: Duration::from_millis(500),
        };

        let cancel_flag = AtomicUsize::new(0);
        if let Some(source) = source {
            if let Err(err) = syntax.update(0, 0, source, None, &cancel_flag) {
                tracing::error!("{:?}", err);
            }
        }

        syntax
    }

    pub fn update(
        &mut self,
        current_rev: u64,
        new_rev: u64,
        source: &Rope,
        syntax_edits: Option<&[SyntaxEdit]>,
        cancellation_flag: &AtomicUsize,
    ) -> Result<(), Error> {
        let mut queue = VecDeque::new();
        queue.push_back(self.root);

        let injection_callback = |language: &InjectionLanguageMarker| {
            let language = match language {
                InjectionLanguageMarker::Name(name) => {
                    LapceLanguage::from_name(name)
                }
                InjectionLanguageMarker::Filename(path) => {
                    LapceLanguage::from_path_raw(path)
                }
                InjectionLanguageMarker::Shebang(id) => LapceLanguage::from_name(id),
            };
            language
                .map(get_highlight_config)
                .unwrap_or(Err(highlight::HighlightIssue::NotAvailable))
        };

        let mut edits = Vec::new();
        if let Some(syntax_edits) = syntax_edits {
            for edit in syntax_edits {
                for edit in &edit.0 {
                    edits.push(edit);
                }
            }
        }

        // This table allows inverse indexing of `layers`.
        // That is by hashing a `Layer` you can find
        // the `LayerId` of an existing equivalent `Layer` in `layers`.
        //
        // It is used to determine if a new layer exists for an injection
        // or if an existing layer needs to be updated.
        let mut layers_table = RawTable::with_capacity(self.layers.len());
        let layers_hasher = RandomState::new();
        // Use the edits to update all layers markers
        fn point_add(a: Point, b: Point) -> Point {
            if b.row > 0 {
                Point::new(a.row.saturating_add(b.row), b.column)
            } else {
                Point::new(a.row, a.column.saturating_add(b.column))
            }
        }
        fn point_sub(a: Point, b: Point) -> Point {
            if a.row > b.row {
                Point::new(a.row.saturating_sub(b.row), a.column)
            } else {
                Point::new(0, a.column.saturating_sub(b.column))
            }
        }

        for (layer_id, layer) in self.layers.iter_mut() {
            // The root layer always covers the whole range (0..usize::MAX)
            if layer.depth == 0 {
                continue;
            }

            if !edits.is_empty() {
                for range in &mut layer.ranges {
                    // Roughly based on https://github.com/tree-sitter/tree-sitter/blob/ddeaa0c7f534268b35b4f6cb39b52df082754413/lib/src/subtree.c#L691-L720
                    // Each is an edit of the text that the one before it made.
                    for edit in &edits {
                        // if edit is after range, skip
                        if edit.start_byte > range.end_byte {
                            // TODO: || (is_noop && edit.start_byte == range.end_byte)
                            continue;
                        }

                        // if edit is before range, shift entire range by len
                        if edit.old_end_byte < range.start_byte {
                            range.start_byte = edit.new_end_byte
                                + (range.start_byte - edit.old_end_byte);
                            range.start_point = point_add(
                                edit.new_end_position,
                                point_sub(range.start_point, edit.old_end_position),
                            );

                            range.end_byte = edit
                                .new_end_byte
                                .saturating_add(range.end_byte - edit.old_end_byte);
                            range.end_point = point_add(
                                edit.new_end_position,
                                point_sub(range.end_point, edit.old_end_position),
                            );
                        }
                        // if the edit starts in the space before and extends into the range
                        else if edit.start_byte < range.start_byte {
                            range.start_byte = edit.new_end_byte;
                            range.start_point = edit.new_end_position;

                            range.end_byte = range
                                .end_byte
                                .saturating_sub(edit.old_end_byte)
                                .saturating_add(edit.new_end_byte);
                            range.end_point = point_add(
                                edit.new_end_position,
                                point_sub(range.end_point, edit.old_end_position),
                            );
                        } else {
                            range.end_byte = range
                                .end_byte
                                .saturating_sub(edit.old_end_byte)
                                .saturating_add(edit.new_end_byte);
                            range.end_point = point_add(
                                edit.new_end_position,
                                point_sub(range.end_point, edit.old_end_position),
                            );
                        }
                    }
                }
            }

            let hash = layers_hasher.hash_one(layer);
            // Safety: insert_no_grow is unsafe because it assumes that the table
            // has enough capacity to hold additional elements.
            // This is always the case as we reserved enough capacity above.
            unsafe { layers_table.insert_no_grow(hash, layer_id) };
        }

        PARSER.with(|ts_parser| {
            let ts_parser = &mut ts_parser.borrow_mut();
            let limit = self.limit.as_micros() as u64;
            ts_parser.parser.set_timeout_micros(limit);
            let mut cursor = ts_parser.cursors.pop().unwrap_or_default();
            // TODO: might need to set cursor range
            cursor.set_byte_range(0..usize::MAX);
            cursor.set_match_limit(TREE_SITTER_MATCH_LIMIT);

            let mut touched = HashSet::new();

            while let Some(layer_id) = queue.pop_front() {
                // Mark the layer as touched
                touched.insert(layer_id);

                let layer = &mut self.layers[layer_id];

                let had_edits = layer.rev == current_rev && syntax_edits.is_some();
                // If a tree already exists, notify it of changes.
                if had_edits {
                    if let Some(tree) = &mut layer.tree {
                        for edit in edits.iter() {
                            tree.edit(edit);
                        }
                    }
                }

                // Re-parse the tree.
                let parsed = layer.parse(
                    &mut ts_parser.parser,
                    source,
                    had_edits,
                    cancellation_flag,
                );
                layer.rev = new_rev;
                match parsed {
                    Ok(()) => {}
                    Err(err) if err == Error::Cancelled || layer_id == self.root => {
                        return Err(err);
                    }
                    Err(err) => {
                        // Its tree is of the old text, whose offsets can be inside of a letter
                        // of the new one.
                        layer.tree = None;
                        tracing::error!("{:?}", err);
                        continue;
                    }
                }

                // Switch to an immutable borrow.
                let layer = &self.layers[layer_id];

                // Process injections.
                if let Some(tree) = layer.try_tree() {
                    let matches = cursor.matches(
                        &layer.config.injections_query,
                        tree.root_node(),
                        RopeProvider(source),
                    );
                    let mut combined_injections =
                        vec![
                            (None, Vec::new(), IncludedChildren::default());
                            layer.config.combined_injections_patterns.len()
                        ];
                    let mut injections = Vec::new();
                    let mut last_injection_end = 0;
                    for mat in matches {
                        let (injection_capture, content_node, included_children) =
                            layer.config.injection_for_match(
                                &layer.config.injections_query,
                                &mat,
                                source,
                            );

                        // in case this is a combined injection save it for more processing later
                        if let Some(combined_injection_idx) = layer
                            .config
                            .combined_injections_patterns
                            .iter()
                            .position(|&pattern| pattern == mat.pattern_index)
                        {
                            let entry =
                                &mut combined_injections[combined_injection_idx];
                            if injection_capture.is_some() {
                                entry.0 = injection_capture;
                            }
                            if let Some(content_node) = content_node {
                                if content_node.start_byte() >= last_injection_end {
                                    entry.1.push(content_node);
                                    last_injection_end = content_node.end_byte();
                                }
                            }
                            entry.2 = included_children;
                            continue;
                        }

                        // Explicitly remove this match so that none of its other captures will remain
                        // in the stream of captures.
                        mat.remove();

                        // If a language is found with the given name, then add a new language layer
                        // to the highlighted document.
                        if let (Some(injection_capture), Some(content_node)) =
                            (injection_capture, content_node)
                        {
                            match (injection_callback)(&injection_capture) {
                                Ok(config) => {
                                    let ranges = intersect_ranges(
                                        &layer.ranges,
                                        &[content_node],
                                        included_children,
                                    );

                                    if !ranges.is_empty() {
                                        if content_node.start_byte()
                                            < last_injection_end
                                        {
                                            continue;
                                        }
                                        last_injection_end = content_node.end_byte();
                                        injections.push((config, ranges));
                                    }
                                }
                                Err(err) => {
                                    tracing::error!("{:?}", err);
                                }
                            }
                        }
                    }

                    for (lang_name, content_nodes, included_children) in
                        combined_injections
                    {
                        if let (Some(lang_name), false) =
                            (lang_name, content_nodes.is_empty())
                        {
                            match (injection_callback)(&lang_name) {
                                Ok(config) => {
                                    let ranges = intersect_ranges(
                                        &layer.ranges,
                                        &content_nodes,
                                        included_children,
                                    );
                                    if !ranges.is_empty() {
                                        injections.push((config, ranges));
                                    }
                                }
                                Err(err) => {
                                    tracing::error!("{:?}", err);
                                }
                            }
                        }
                    }

                    let depth = layer.depth + 1;
                    // TODO: can't inline this since matches borrows self.layers
                    for (config, ranges) in injections {
                        let new_layer = LanguageLayer {
                            tree: None,
                            config,
                            depth,
                            ranges,
                            _parent: Some(layer_id),
                            rev: 0,
                        };

                        // Find an identical existing layer
                        let layer = layers_table
                            .get(layers_hasher.hash_one(&new_layer), |&it| {
                                self.layers[it] == new_layer
                            })
                            .copied();

                        // ...or insert a new one.
                        let layer_id =
                            layer.unwrap_or_else(|| self.layers.insert(new_layer));

                        queue.push_back(layer_id);
                    }
                }

                // TODO: pre-process local scopes at this time, rather than highlight?
                // would solve problems with locals not working across boundaries
            }

            // Return the cursor back in the pool.
            ts_parser.cursors.push(cursor);

            // Remove all untouched layers
            self.layers.retain(|id, _| touched.contains(&id));

            Ok(())
        })
    }

    pub fn try_tree(&self) -> Option<&Tree> {
        self.layers[self.root].try_tree()
    }

    /// Iterate over the highlighted regions for a given slice of source code.
    pub fn highlight_iter<'a>(
        &'a self,
        source: &'a Rope,
        range: Option<std::ops::Range<usize>>,
        cancellation_flag: Option<&'a AtomicUsize>,
    ) -> impl Iterator<Item = Result<HighlightEvent, Error>> + 'a {
        let mut layers = self
            .layers
            .iter()
            .filter_map(|(_, layer)| {
                // TODO: if range doesn't overlap layer range, skip it

                // Reuse a cursor from the pool if available.
                let mut cursor = PARSER.with(|ts_parser| {
                    let highlighter = &mut ts_parser.borrow_mut();
                    highlighter.cursors.pop().unwrap_or_default()
                });

                // The `captures` iterator borrows the `Tree` and the `QueryCursor`, which
                // prevents them from being moved. But both of these values are really just
                // pointers, so it's actually ok to move them.
                let cursor_ref = unsafe {
                    mem::transmute::<
                        &mut tree_sitter::QueryCursor,
                        &mut tree_sitter::QueryCursor,
                    >(&mut cursor)
                };

                // if reusing cursors & no range this resets to whole range
                cursor_ref.set_byte_range(range.clone().unwrap_or(0..usize::MAX));
                cursor_ref.set_match_limit(TREE_SITTER_MATCH_LIMIT);

                let mut captures = cursor_ref
                    .captures(
                        &layer.config.query,
                        layer.try_tree()?.root_node(),
                        RopeProvider(source),
                    )
                    .peekable();

                // If there's no captures, skip the layer
                captures.peek()?;

                Some(HighlightIterLayer {
                    highlight_end_stack: Vec::new(),
                    scope_stack: vec![LocalScope {
                        inherits: false,
                        range: 0..usize::MAX,
                        local_defs: Vec::new(),
                    }],
                    cursor,
                    _tree: None,
                    captures: RefCell::new(captures),
                    config: layer.config.as_ref(), // TODO: just reuse `layer`
                    depth: layer.depth,            // TODO: just reuse `layer`
                })
            })
            .collect::<Vec<_>>();

        layers.sort_unstable_by_key(|layer| layer.sort_key());

        let mut result = HighlightIter {
            source,
            byte_offset: range.map_or(0, |r| r.start),
            cancellation_flag,
            iter_count: 0,
            layers,
            next_event: None,
            last_highlight_range: None,
        };
        result.sort_layers();
        result
    }
}

#[derive(Clone)]
pub struct Syntax {
    pub rev: u64,
    pub language: LapceLanguage,
    pub text: Rope,
    pub layers: Option<SyntaxLayers>,
    pub lens: Lens,
    pub normal_lines: Vec<usize>,
    pub line_height: usize,
    pub lens_height: usize,
    pub styles: Option<Spans<Style>>,
    pub cancel_flag: Arc<AtomicUsize>,
}

impl std::fmt::Debug for Syntax {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Syntax")
            .field("rev", &self.rev)
            .field("language", &self.language)
            .field("text", &self.text)
            .field("normal_lines", &self.normal_lines)
            .field("line_height", &self.line_height)
            .field("lens_height", &self.lens_height)
            .field("styles", &self.styles)
            .finish()
    }
}

impl Syntax {
    pub fn init(path: &Path) -> Syntax {
        let language = LapceLanguage::from_path(path);
        Syntax::from_language(language)
    }

    pub fn plaintext() -> Syntax {
        Self::from_language(LapceLanguage::PlainText)
    }

    pub fn from_language(language: LapceLanguage) -> Syntax {
        let highlight = get_highlight_config(language).ok();
        Syntax {
            rev: 0,
            language,
            text: Rope::from(""),
            layers: highlight.map(SyntaxLayers::new_empty),
            lens: Self::lens_from_normal_lines(0, 0, 0, &Vec::new()),
            line_height: 0,
            lens_height: 0,
            normal_lines: Vec::new(),
            styles: None,
            cancel_flag: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Parses `new_text` and makes its colours. After an error, as when it is cancelled, the
    /// colours and the revision are those of the text before, and the trees are of neither: go on
    /// with the `Syntax` that this one is a clone of.
    pub fn parse(
        &mut self,
        new_rev: u64,
        new_text: Rope,
        edits: Option<&[SyntaxEdit]>,
    ) -> Result<(), Error> {
        let layers = match &mut self.layers {
            Some(layers) => layers,
            None => return Ok(()),
        };
        let edits = edits.filter(|edits| new_rev == self.rev + edits.len() as u64);
        layers.update(self.rev, new_rev, &new_text, edits, &self.cancel_flag)?;
        let tree = layers.try_tree();

        let styles = if tree.is_some() {
            let mut current_hl: Option<Highlight> = None;
            let mut highlights: SpansBuilder<Style> =
                SpansBuilder::new(new_text.len());

            for highlight in layers.highlight_iter(
                &new_text,
                Some(0..new_text.len()),
                Some(&self.cancel_flag),
            ) {
                match highlight? {
                    HighlightEvent::Source { start, end } => {
                        if let Some(hl) = current_hl {
                            if let Some(hl) = SCOPES.get(hl.0) {
                                highlights.add_span(
                                    Interval::new(start, end),
                                    Style {
                                        fg_color: Some(hl.to_string()),
                                    },
                                );
                            }
                        }
                    }
                    HighlightEvent::HighlightStart(hl) => {
                        current_hl = Some(hl);
                    }
                    HighlightEvent::HighlightEnd => current_hl = None,
                }
            }

            Some(highlights.build())
        } else {
            None
        };

        let normal_lines = if let Some(tree) = tree {
            let mut cursor = tree.walk();
            let mut normal_lines = HashSet::new();
            self.language.walk_tree(&mut cursor, &mut normal_lines);
            normal_lines.into_iter().sorted().collect::<Vec<usize>>()
        } else {
            Vec::new()
        };

        let lens = Self::lens_from_normal_lines(
            new_text.line_of_offset(new_text.len()) + 1,
            self.line_height,
            self.lens_height,
            &normal_lines,
        );

        self.rev = new_rev;
        self.lens = lens;
        self.normal_lines = normal_lines;
        self.styles = styles;
        self.text = new_text;
        Ok(())
    }

    pub fn update_lens_height(&mut self, line_height: usize, lens_height: usize) {
        self.lens = Self::lens_from_normal_lines(
            self.text.line_of_offset(self.text.len()) + 1,
            line_height,
            lens_height,
            &self.normal_lines,
        );
        self.line_height = line_height;
        self.lens_height = lens_height;
    }

    pub fn lens_from_normal_lines(
        total_lines: usize,
        line_height: usize,
        lens_height: usize,
        normal_lines: &[usize],
    ) -> Lens {
        let mut builder = LensBuilder::new();
        let mut current_line = 0;
        for normal_line in normal_lines.iter() {
            let normal_line = *normal_line;
            if normal_line > current_line {
                builder.add_section(normal_line - current_line, lens_height);
            }
            builder.add_section(1, line_height);
            current_line = normal_line + 1;
        }
        if current_line < total_lines {
            builder.add_section(total_lines - current_line, lens_height);
        }
        builder.build()
    }

    pub fn find_matching_pair(&self, offset: usize) -> Option<usize> {
        let tree = self.layers.as_ref()?.try_tree()?;
        let node = tree
            .root_node()
            .descendant_for_byte_range(offset, offset + 1)?;
        let char = node.kind().chars().next()?;
        let tag: &'static str = matching_bracket_general(char)?;

        if let Some(offset) = self.find_tag_in_siblings(node, true, tag) {
            return Some(offset);
        }
        if let Some(offset) = self.find_tag_in_siblings(node, false, tag) {
            return Some(offset);
        }
        None
    }

    pub fn parent_offset(&self, offset: usize) -> Option<usize> {
        let tree = self.layers.as_ref()?.try_tree()?;
        let node = tree
            .root_node()
            .descendant_for_byte_range(offset, offset + 1)?;
        let parent = node.parent()?;
        Some(parent.start_byte())
    }

    pub fn find_tag(
        &self,
        offset: usize,
        previous: bool,
        tag: &str,
    ) -> Option<usize> {
        let tree = self.layers.as_ref()?.try_tree()?;
        let node = tree
            .root_node()
            .descendant_for_byte_range(offset, offset + 1)?;

        if let Some(offset) = self.find_tag_in_siblings(node, previous, tag) {
            return Some(offset);
        }

        if let Some(offset) = self.find_tag_in_children(node, tag) {
            return Some(offset);
        }

        let mut node = node;
        while let Some(parent) = node.parent() {
            if let Some(offset) = self.find_tag_in_siblings(parent, previous, tag) {
                return Some(offset);
            }
            node = parent;
        }
        None
    }

    fn find_tag_in_siblings(
        &self,
        node: Node,
        previous: bool,
        tag: &str,
    ) -> Option<usize> {
        let mut node = node;
        while let Some(sibling) = if previous {
            node.prev_sibling()
        } else {
            node.next_sibling()
        } {
            if sibling.kind() == tag {
                let offset = sibling.start_byte();
                return Some(offset);
            }
            node = sibling;
        }
        None
    }

    fn find_tag_in_children(&self, node: Node, tag: &str) -> Option<usize> {
        for i in 0..node.child_count() {
            if let Some(child) = node.child(i) {
                if child.kind() == tag {
                    let offset = child.start_byte();
                    return Some(offset);
                }
            }
        }
        None
    }

    pub fn sticky_headers(&self, offset: usize) -> Option<Vec<usize>> {
        let tree = self.layers.as_ref()?.try_tree()?;
        let mut node = tree.root_node().descendant_for_byte_range(offset, offset)?;
        let mut offsets = Vec::new();
        let sticky_header_tags = self.language.sticky_header_tags();
        loop {
            if sticky_header_tags.iter().any(|t| *t == node.kind()) {
                offsets.push(node.start_byte());
            }
            if let Some(p) = node.parent() {
                node = p;
            } else {
                break;
            }
        }
        Some(offsets)
    }

    pub fn find_enclosing_parentheses(
        &self,
        offset: usize,
    ) -> Option<(usize, usize)> {
        if offset >= self.text.len() {
            return None;
        }

        let tree = self.layers.as_ref()?.try_tree()?;
        let mut node = tree.root_node().descendant_for_byte_range(offset, offset)?;

        loop {
            let start = node.start_byte();
            if start >= self.text.len() {
                return None;
            }
            if start < offset {
                let c = self.text.byte_at(start) as char;
                if c == '(' {
                    let end = self.find_matching_pair(start)?;
                    if end >= offset && start < offset {
                        return Some((start, end));
                    }
                }
            }
            if let Some(sibling) = node.prev_sibling() {
                node = sibling;
            } else if let Some(parent) = node.parent() {
                node = parent;
            } else {
                return None;
            }
        }
    }

    /// The nearest pair of brackets with `offset` between them, or right before the closing one.
    pub fn find_enclosing_pair(&self, offset: usize) -> Option<(usize, usize)> {
        self.enclosing_pair(offset, &mut 0)
    }

    /// `looked_at` counts the nodes it looks at.
    fn enclosing_pair(
        &self,
        offset: usize,
        looked_at: &mut usize,
    ) -> Option<(usize, usize)> {
        if self.language == LapceLanguage::Markdown {
            // Its tree is of blocks, and the brackets in their text are not in it.
            return None;
        }
        if offset >= self.text.len() {
            return None;
        }

        // Both brackets of a pair are children of one node, which holds the offset too. Down from
        // the root, since a node finds its parent from there each time.
        let tree = self.layers.as_ref()?.try_tree()?;
        let mut cursor = tree.walk();
        let mut around = vec![cursor.node()];
        while cursor.goto_first_child_for_byte(offset).is_some() {
            *looked_at += 1;
            around.push(cursor.node());
        }
        let mut pairs = around.into_iter().rev();
        pairs.find_map(|node| pair_in(node, offset, looked_at))
    }
}

/// How many children on each side of the caret are looked at for a bracket, and how many at the
/// ends of the node, where most brackets are. A node can have as many as the text has lines.
const NEAR: usize = 100;
const AT_THE_ENDS: usize = 8;

/// The nearest pair of brackets around `offset` that are children of `node`.
fn pair_in(
    node: Node,
    offset: usize,
    looked_at: &mut usize,
) -> Option<(usize, usize)> {
    const PAIRS: [(&str, &str); 3] = [("(", ")"), ("[", "]"), ("{", "}")];
    let count = node.child_count();
    let mut child = |n: usize| {
        *looked_at += 1;
        node.child(n)
    };
    let (mut before, mut end) = (0, count);
    while before < end {
        let middle = before + (end - before) / 2;
        if child(middle)?.start_byte() < offset {
            before = middle + 1;
        } else {
            end = middle;
        }
    }

    let near = before.saturating_sub(NEAR);
    let backwards = (near..before).rev().chain((0..near.min(AT_THE_ENDS)).rev());
    let mut closed = [0usize; 3];
    for n in backwards {
        let bracket = child(n)?;
        if bracket.is_missing() {
            continue;
        }
        let kind = bracket.kind();
        let Some(pair) = PAIRS.iter().position(|(a, b)| kind == *a || kind == *b)
        else {
            continue;
        };
        let (open, close) = PAIRS[pair];
        if kind == close {
            closed[pair] += 1;
            continue;
        }
        if closed[pair] > 0 {
            closed[pair] -= 1;
            continue;
        }
        let near = (before + NEAR).min(count);
        let forwards =
            (before..near).chain(near.max(count.saturating_sub(AT_THE_ENDS))..count);
        let mut opened = 0;
        for n in forwards {
            let other = child(n)?;
            if other.is_missing() {
                continue;
            }
            if other.kind() == open {
                opened += 1;
            } else if other.kind() == close {
                if opened == 0 {
                    return Some((bracket.start_byte(), other.start_byte()));
                }
                opened -= 1;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use floem_rope::{Delta, DeltaBuilder};

    use super::*;

    #[test]
    fn test_lens() {
        let lens = Syntax::lens_from_normal_lines(5, 25, 2, &[4]);
        assert_eq!(5, lens.len());
        assert_eq!(8, lens.height_of_line(4));
        assert_eq!(33, lens.height_of_line(5));

        let lens = Syntax::lens_from_normal_lines(5, 25, 2, &[3]);
        assert_eq!(5, lens.len());
        assert_eq!(6, lens.height_of_line(3));
        assert_eq!(31, lens.height_of_line(4));
        assert_eq!(33, lens.height_of_line(5));
    }

    #[test]
    fn test_lens_iter() {
        let lens = Syntax::lens_from_normal_lines(5, 25, 2, &[0, 2, 4]);
        assert_eq!(5, lens.len());
        let mut iter = lens.iter_chunks(2..5);
        assert_eq!(Some((2, 25)), iter.next());
        assert_eq!(Some((3, 2)), iter.next());
        assert_eq!(Some((4, 25)), iter.next());
        assert_eq!(None, iter.next());

        let lens =
            Syntax::lens_from_normal_lines(91, 25, 2, &[0, 11, 14, 54, 57, 90]);
        assert_eq!(91, lens.len());
        let mut iter = lens.iter_chunks(89..91);
        assert_eq!(Some((89, 2)), iter.next());
        assert_eq!(Some((90, 25)), iter.next());
        assert_eq!(None, iter.next());
    }

    /// The predicates have the text of each string and number read. The text in a string is JSON
    /// too.
    const QUERY: &str = r#"
        ((string) @string (#match? @string "."))
        ((number) @constant (#match? @constant "."))
    "#;
    const EMBEDDED: &str = r#"
        ((string_content) @injection.content (#set! injection.language "json"))
    "#;

    /// The parser looks at its limits after some steps alone, for which a text has to be long.
    const MANY: usize = 1000;

    pub(super) fn json(text: &str) -> Syntax {
        let language = tree_sitter_json::language();
        let config =
            HighlightConfiguration::new(language, QUERY, EMBEDDED, "").unwrap();
        let config = Arc::new(config);
        highlight::set_highlight_config(LapceLanguage::Json, config.clone());
        let mut syntax = Syntax::from_language(LapceLanguage::Json);
        syntax.parse(1, Rope::from(text), None).unwrap();
        syntax
    }

    /// The parts of the text that have the colour, in one.
    fn coloured(syntax: &Syntax, colour: &str) -> String {
        let styles = syntax.styles.as_ref().expect("colours");
        styles
            .iter()
            .filter(|(_, style)| style.fg_color.as_deref() == Some(colour))
            .map(|(range, _)| syntax.text.slice_to_cow(range.start()..range.end()))
            .collect()
    }

    fn strings(word: &str) -> String {
        format!("[{}1]", format!("\"{word}\", ").repeat(MANY))
    }

    /// Claims that `parse` of another text gives `err`, and leaves the colours as they are, whatever
    /// is at the places of the old text in the new one, and that they are made by the next parse.
    #[track_caller]
    fn assert_colours_stay(fail: impl Fn(&mut Syntax), err: Error) {
        let syntax = json(&strings("a.b"));
        let old = "\"a.b\"".repeat(MANY);
        assert_eq!(coloured(&syntax, "string"), old);
        for text in [strings("\u{5b57}\u{2192}"), strings("a"), strings("a.b.c")] {
            let mut failed = syntax.clone();
            fail(&mut failed);
            let parsed = failed.parse(2, Rope::from(&text), None);
            assert_eq!(parsed, Err(err.clone()));
            assert_eq!(failed.rev, 1);
            assert_eq!(coloured(&failed, "string"), old);

            let mut next = syntax.clone();
            next.parse(3, Rope::from(&text), None).unwrap();
            let word = text.split(',').next().unwrap().trim_start_matches('[');
            assert_eq!(coloured(&next, "string"), word.repeat(MANY));
        }
    }

    #[test]
    fn a_cancelled_parse_leaves_the_colours() {
        let cancel = |syntax: &mut Syntax| {
            syntax.cancel_flag = Arc::new(AtomicUsize::new(1));
        };
        assert_colours_stay(cancel, Error::Cancelled);
    }

    #[test]
    fn a_parse_that_takes_too_long_leaves_the_colours() {
        let hurry = |syntax: &mut Syntax| {
            syntax.layers.as_mut().unwrap().limit = Duration::from_micros(1);
        };
        assert_colours_stay(hurry, Error::TimedOut);
    }

    /// The letters of a cancelled parse are in none of the edits that the next one is given.
    #[test]
    fn a_parse_after_a_cancelled_one_makes_the_colours_of_the_whole_text() {
        let syntax = json(&strings("a.b"));
        let cancelled = strings("a.b").replacen("a.b", "a\u{5b57}\u{2192}.b", 1);
        let end = cancelled.len() - 1;
        let text = format!("{}, \"c\"]", &cancelled[..end]);
        let at = |offset| Point::new(0, offset);
        let edit = SyntaxEdit::new(vec![tree_sitter::InputEdit {
            start_byte: end,
            old_end_byte: end,
            new_end_byte: text.len() - 1,
            start_position: at(end),
            old_end_position: at(end),
            new_end_position: at(text.len() - 1),
        }]);
        let mut next = syntax.clone();
        next.parse(3, Rope::from(&text), Some(&[edit])).unwrap();
        assert_eq!(coloured(&next, "string"), coloured(&json(&text), "string"));
    }

    /// Its tree is only gone on with if the place of its text is found again.
    #[test]
    fn an_embedded_language_goes_along_with_edits() {
        let text = Rope::from("[\n1, \"[2, 3]\", 4]");
        let syntax = json(&text.to_string());
        let layers = |syntax: &Syntax| {
            let layers = &syntax.layers.as_ref().unwrap().layers;
            layers.keys().collect::<HashSet<_>>()
        };
        assert_eq!(layers(&syntax).len(), 2);
        let (before, start, inside, after) = (2, 6, 8, text.len() - 1);
        for edits in [
            vec![(before, "\u{5b57}")],
            vec![(before, "5,\n")],
            vec![(inside, "6")],
            vec![(start, "[1], ")],
            vec![(before, "5, "), (inside, "\u{f6}"), (after, "7")],
        ] {
            let mut delta = DeltaBuilder::new(text.len());
            for (at, new) in &edits {
                delta.replace(Interval::new(*at, *at), Rope::from(*new));
            }
            let delta = delta.build();
            let edit = SyntaxEdit::from_delta(&text, delta.clone());
            let mut next = syntax.clone();
            let new_text = delta.apply(&text);
            next.parse(2, new_text.clone(), Some(&[edit])).unwrap();
            assert_eq!(layers(&next), layers(&syntax), "{edits:?}");
            let anew = json(&new_text.to_string());
            for colour in ["string", "constant"] {
                let found = coloured(&next, colour);
                assert_eq!(found, coloured(&anew, colour), "{edits:?}");
            }
        }
    }

    /// A parse is given all the edits that came while the one before it ran.
    #[test]
    fn an_embedded_language_goes_along_with_an_edit_of_another_edits_text() {
        let mut text = Rope::from("[\n1, \"[2, 3]\", 4]");
        let mut syntax = json(&text.to_string());
        let mut edits = Vec::new();
        for (from, to, new) in [(6, 6, "[7, 8], 9"), (11, 14, "")] {
            let interval = Interval::new(from, to);
            let delta = Delta::simple_edit(interval, Rope::from(new), text.len());
            edits.push(SyntaxEdit::from_delta(&text, delta.clone()));
            text = delta.apply(&text);
        }
        syntax.parse(3, text.clone(), Some(&edits)).unwrap();
        let anew = json(&text.to_string());
        for colour in ["string", "constant"] {
            assert_eq!(coloured(&syntax, colour), coloured(&anew, colour));
        }
    }

    /// The file is one string to its own language, which is soon parsed.
    #[test]
    fn an_embedded_language_that_takes_too_long_has_no_colours() {
        let numbers = |before: &str| {
            let numbers = "123, ".repeat(MANY);
            format!("\"{before}[{numbers}1]\"")
        };
        let old = numbers("");
        let syntax = json(&old);
        assert_eq!(coloured(&syntax, "constant"), "123".repeat(MANY) + "1");
        for text in [numbers("\u{5b57}\u{2192}"), "\"[1]\"".to_string()] {
            let mut slow = syntax.clone();
            slow.layers.as_mut().unwrap().limit = Duration::from_micros(1);
            let parsed = slow.parse(2, Rope::from(&text), None);
            assert_eq!(parsed, Ok(()));
            assert!(coloured(&slow, "string").starts_with('"'));

            slow.layers.as_mut().unwrap().limit = Duration::from_secs(5);
            slow.parse(3, Rope::from(&text), None).unwrap();
            assert!(coloured(&slow, "constant").ends_with('1'));
        }
        // As long as the old text, so that it is in the layer of the old one.
        let as_long = old.replacen(
            "123, 123, 123, ",
            "a\u{5b57}\u{5b57}\u{5b57}\u{5b57}, ",
            1,
        );
        assert_eq!(as_long.len(), old.len());
        let mut slow = syntax.clone();
        slow.layers.as_mut().unwrap().limit = Duration::from_micros(1);
        slow.parse(2, Rope::from(&as_long), None).unwrap();
        assert_eq!(coloured(&slow, "constant"), "");
    }

    /// The nearest pair of brackets around `offset` in a text with no bracket in a string.
    fn pair_around(text: &str, offset: usize) -> Option<(usize, usize)> {
        let mut open = Vec::new();
        for (at, byte) in text.bytes().enumerate() {
            match byte {
                b'[' | b'{' => open.push(at),
                b']' | b'}' => {
                    let start = open.pop()?;
                    if start < offset && offset <= at {
                        return Some((start, at));
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[test]
    fn the_enclosing_pair_is_the_nearest_around_the_offset() {
        let mut state = 5u64;
        let mut below = move |n: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695);
            (state >> 33) % n
        };
        fn value(depth: usize, below: &mut impl FnMut(u64) -> u64) -> String {
            let many = below(4) as usize;
            match below(if depth == 0 { 1 } else { 3 }) {
                0 => "12".to_string(),
                1 => {
                    let all: Vec<_> =
                        (0..many).map(|_| value(depth - 1, below)).collect();
                    format!("[{}]", all.join(", "))
                }
                _ => {
                    let entry = |_| format!("\"a\": {}", value(depth - 1, below));
                    let all: Vec<_> = (0..many).map(entry).collect();
                    format!("{{{}}}", all.join(","))
                }
            }
        }
        for _ in 0..200 {
            let text = format!("[{}]", value(5, &mut below));
            let syntax = json(&text);
            for offset in 0..text.len() {
                let expected = pair_around(&text, offset);
                let found = syntax.find_enclosing_pair(offset);
                assert_eq!(found, expected, "{offset} in {text}");
            }
        }
    }

    #[test]
    fn the_enclosing_pair_is_found_in_a_text_with_an_error() {
        let text = "{\"a\": [1, 2, \"b\": {\"c\": 3}}";
        let syntax = json(text);
        let at = |what: &str| text.find(what).unwrap();
        let found = syntax.find_enclosing_pair(at("3"));
        assert_eq!(found, Some((at("{\"c"), text.len() - 2)));
    }

    /// The parser puts a bracket that it misses into the tree, where the text has none.
    #[test]
    fn a_missing_bracket_is_half_of_no_pair() {
        let text = "{\"a\": [1, 2}";
        assert_eq!(json(text).find_enclosing_pair(9), Some((0, text.len() - 1)));
    }

    /// The caret is in a pair that is not whole, beside one that is.
    #[test]
    fn a_bracket_is_no_half_of_a_pair_that_another_has() {
        assert_eq!(json("}1[{]],[").find_enclosing_pair(5), None);
        assert_eq!(json("[[{]").find_enclosing_pair(1), None);
    }

    #[test]
    fn the_enclosing_pair_costs_no_more_in_a_longer_text() {
        let looked_at = |rows: usize| {
            let row = "[1, {\"a\": 2}],\n";
            let text = format!("[\n{}3]", row.repeat(rows));
            let syntax = json(&text);
            let at = 2 + rows / 2 * row.len();
            [(at, 0), (at + 7, at + 4), (text.len() - 1, 0)].map(
                |(offset, start)| {
                    let mut looked_at = 0;
                    let pair = syntax.enclosing_pair(offset, &mut looked_at);
                    assert_eq!(
                        pair.map(|(start, _)| start),
                        Some(start),
                        "{offset}"
                    );
                    looked_at
                },
            )
        };
        let (short, long) = (looked_at(300), looked_at(2_000));
        for (short, long) in short.into_iter().zip(long) {
            assert!(long < 2 * short, "{short} nodes, {long} in the longer text");
        }
    }
}
