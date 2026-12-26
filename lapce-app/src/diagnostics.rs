//! What the language servers have told of a file.

use std::{
    ops::{Deref, Range},
    sync::Arc,
};

use floem::reactive::{RwSignal, SignalWith};
use lsp_types::{Diagnostic, DiagnosticSeverity};

#[derive(Clone, Debug)]
pub struct DiagnosticData {
    pub expanded: RwSignal<bool>,
    pub diagnostics: RwSignal<Diagnostics>,
}

impl DiagnosticData {
    pub fn of_severity(
        &self,
        severity: DiagnosticSeverity,
    ) -> Vec<EditorDiagnostic> {
        self.diagnostics.with(|all| {
            let of_it =
                |d: &&EditorDiagnostic| d.diagnostic.severity == Some(severity);
            all.iter().filter(of_it).cloned().collect()
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorDiagnostic {
    /// Where it is in the text of an open file, after the edits since. Start and end can be the same
    /// place.
    pub range: Option<(usize, usize)>,
    pub diagnostic: Diagnostic,
}

impl From<Diagnostic> for EditorDiagnostic {
    fn from(diagnostic: Diagnostic) -> Self {
        EditorDiagnostic {
            range: None,
            diagnostic,
        }
    }
}

impl EditorDiagnostic {
    /// The offset of its last character. A range up to a line's start is not on that line.
    pub fn last_offset(&self) -> Option<usize> {
        let (start, end) = self.range?;
        Some(if end > start { end - 1 } else { end })
    }
}

/// The diagnostics of a file in the order of their places, and an index to find those of a line
/// without a look at all of them.
#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    all: im::Vector<EditorDiagnostic>,
    index: Arc<Index>,
}

impl Deref for Diagnostics {
    type Target = im::Vector<EditorDiagnostic>;

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

impl From<im::Vector<EditorDiagnostic>> for Diagnostics {
    /// Those with a place are in the order of their starts, after those without one.
    fn from(all: im::Vector<EditorDiagnostic>) -> Self {
        let index = Arc::new(Index::new(&all));
        Diagnostics { all, index }
    }
}

impl Diagnostics {
    /// Those with any of their place within `line`, a line's offsets, in their order.
    pub fn on_line(
        &self,
        line: &Range<usize>,
    ) -> impl Iterator<Item = &EditorDiagnostic> {
        self.index.on_line(line).into_iter().map(|n| &self.all[n])
    }
}

/// A tree over the diagnostics, since one that starts far above a line can reach it. The node `n`
/// has the nodes `2 * n` and `2 * n + 1` below it, and the diagnostics are the last row.
#[derive(Debug, Default)]
struct Index {
    starts: Vec<Option<usize>>,
    /// The furthest last offset below each node.
    furthest: Vec<Option<usize>>,
}

impl Index {
    fn new(all: &im::Vector<EditorDiagnostic>) -> Self {
        let starts: Vec<_> = all.iter().map(|d| d.range.map(|(s, _)| s)).collect();
        debug_assert!(starts.is_sorted());
        let leaves = all.len().next_power_of_two();
        let mut furthest = vec![None; leaves];
        furthest.extend(all.iter().map(EditorDiagnostic::last_offset));
        furthest.resize(2 * leaves, None);
        for n in (1..leaves).rev() {
            furthest[n] = furthest[2 * n].max(furthest[2 * n + 1]);
        }
        Index { starts, furthest }
    }

    fn on_line(&self, line: &Range<usize>) -> Vec<usize> {
        let started = self.starts.partition_point(|start| *start < Some(line.end));
        let mut found = Vec::new();
        if started > 0 {
            self.find(
                1,
                0..self.furthest.len() / 2,
                started,
                line.start,
                &mut found,
            );
        }
        found
    }

    /// Adds those of `below`, the diagnostics below `node`, that are among the first `started` and
    /// reach `offset`.
    fn find(
        &self,
        node: usize,
        below: Range<usize>,
        started: usize,
        offset: usize,
        found: &mut Vec<usize>,
    ) {
        #[cfg(feature = "test-support")]
        crate::test_support::count_a_diagnostic_looked_at();
        if below.start >= started || self.furthest[node] < Some(offset) {
            return;
        }
        if below.len() == 1 {
            found.push(below.start);
            return;
        }
        let middle = below.start + below.len() / 2;
        self.find(2 * node, below.start..middle, started, offset, found);
        self.find(2 * node + 1, middle..below.end, started, offset, found);
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagnostics, EditorDiagnostic};

    fn at(range: Option<(usize, usize)>) -> EditorDiagnostic {
        EditorDiagnostic {
            range,
            diagnostic: Default::default(),
        }
    }

    fn is_on_line(place: Option<(usize, usize)>, from: usize, to: usize) -> bool {
        place.is_some_and(|(start, end)| {
            let last = if end > start { end - 1 } else { end };
            start < to && from <= last
        })
    }

    #[test]
    fn the_diagnostics_of_a_line_are_those_a_look_at_all_finds() {
        let mut state = 7u64;
        let mut below = |n: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695);
            (state >> 33) as usize % n
        };
        for count in (0..20).chain([31, 32, 33, 200]) {
            for _ in 0..20 {
                let mut places: Vec<_> = (0..count)
                    .map(|_| {
                        let start = below(60);
                        let len = [0, 0, 1, 3, 10, 60][below(6)];
                        (below(9) > 0).then_some((start, start + len))
                    })
                    .collect();
                places.sort();
                let all: im::Vector<_> = places.iter().copied().map(at).collect();
                let all = Diagnostics::from(all);
                for from in 0..70 {
                    for to in [from, from + 1, from + 7, usize::MAX] {
                        let found: Vec<_> =
                            all.on_line(&(from..to)).map(|d| d.range).collect();
                        let expected: Vec<_> = places
                            .iter()
                            .copied()
                            .filter(|place| is_on_line(*place, from, to))
                            .collect();
                        assert_eq!(found, expected, "{from}..{to} in {places:?}");
                    }
                }
            }
        }
    }
}
