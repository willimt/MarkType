//! Block-level source baseline tracking so untouched blocks remain byte-identical on save.

use crate::rich_editor::{
    formats::{BlockSpan, MarkdownFormat},
    model::{Node, Schema},
};
use std::{borrow::Cow, ops::Range, sync::Arc};

/// The source the document was read from, block by block, so writing the
/// document back keeps the exact bytes of every block left untouched.
#[derive(Default)]
pub(super) struct Baseline {
    pub(super) source: String,
    pub(super) entries: Vec<BaselineEntry>,
    pub(super) by_key: std::collections::HashMap<String, Vec<usize>>,
    pub(super) trailing: std::ops::Range<usize>,
}

pub(super) struct BaselineEntry {
    pub(super) node: Option<Node>,
    pub(super) range: std::ops::Range<usize>,
    pub(super) gap: std::ops::Range<usize>,
}

impl Baseline {
    /// Rebuild a cold index from the original source. Its document may
    /// differ from the current nodes if there were edits before the restore.
    pub(super) fn rebuild(
        markdown: &MarkdownFormat,
        schema: &Schema,
        source: String,
    ) -> Option<Self> {
        let (normalized, offsets, _) = normalize_line_endings_with_map(&source);
        if normalized.trim().is_empty() {
            return Some(Self {
                source,
                ..Self::default()
            });
        }
        let (doc, spans) = markdown.parse_for_open(schema, &normalized).ok()?;
        let mut index = Self::index(markdown, &doc, &spans, &normalized, &offsets);
        index.source = source;
        Some(index)
    }

    pub(super) fn new(
        markdown: &MarkdownFormat,
        doc: &Node,
        spans: &[BlockSpan],
        normalized: &str,
        raw_source: String,
        norm_to_orig: &OriginalOffsets,
    ) -> Self {
        let mut index = Self::index(markdown, doc, spans, normalized, norm_to_orig);
        index.source = raw_source;
        index
    }

    fn index(
        markdown: &MarkdownFormat,
        doc: &Node,
        spans: &[BlockSpan],
        normalized: &str,
        norm_to_orig: &OriginalOffsets,
    ) -> Self {
        let map = |idx: usize| norm_to_orig.original(idx.min(normalized.len()));
        let mut entries = Vec::with_capacity(spans.len());
        let mut by_key: std::collections::HashMap<String, Vec<usize>> = Default::default();
        let mut index = 0;
        let mut prev_end = 0;
        for span in spans {
            let start = span.range.start.max(prev_end);
            let mut end = span.range.end.clamp(start, normalized.len());
            while end > start && normalized.as_bytes()[end - 1] == b'\n' {
                end -= 1;
            }
            let node =
                (span.nodes == 1 && index < doc.child_count()).then(|| doc.child(index).clone());
            if let Some(node) = &node {
                by_key
                    .entry(markdown.serialize_block(node, false))
                    .or_default()
                    .push(entries.len());
            }
            entries.push(BaselineEntry {
                node,
                range: map(start)..map(end),
                gap: map(prev_end)..map(start),
            });
            index += span.nodes;
            prev_end = end;
        }
        let trailing = map(prev_end)..map(normalized.len());
        Self {
            source: String::new(),
            entries,
            by_key,
            trailing,
        }
    }

    pub(super) fn find(
        &self,
        markdown: &MarkdownFormat,
        node: &Node,
        expected: usize,
    ) -> Option<usize> {
        for e in [expected, expected + 1] {
            if self.entries.get(e).and_then(|x| x.node.as_ref()) == Some(node) {
                return Some(e);
            }
        }
        let candidates = self.by_key.get(&markdown.serialize_block(node, false))?;
        candidates
            .iter()
            .copied()
            .find(|&e| e >= expected)
            .or_else(|| candidates.first().copied())
    }
}

pub(super) fn is_spacing(gap: &str) -> bool {
    gap.chars().all(|c| c.is_whitespace() || c == '\u{feff}')
}

pub(super) fn is_empty_paragraph(node: &Node) -> bool {
    node.ty().name() == "paragraph" && node.content().size() == 0
}

pub(super) fn same_blocks(a: &Node, b: &Node) -> bool {
    fn blocks(doc: &Node) -> impl Iterator<Item = &Node> {
        doc.content()
            .iter()
            .filter(|node| !is_empty_paragraph(node))
    }
    blocks(a).eq(blocks(b))
}

/// A round-tripped document. While typing, only the active block's length
/// can change. Rebase the other source ranges only when changing blocks.
#[derive(Clone)]
pub(super) struct VerifiedBlock {
    doc: Node,
    index: usize,
    suffix: usize,
    ranges: Arc<[Range<usize>]>,
}

impl VerifiedBlock {
    pub(super) fn from_parse(
        doc: &Node,
        head: usize,
        text: &str,
        spans: &[BlockSpan],
        offsets: &OriginalOffsets,
    ) -> Option<Self> {
        // Ambiguous source ranges and document-wide link/footnote definitions
        // always go through the complete parser.
        if spans.len() != doc.child_count()
            || spans.iter().any(|span| span.nodes != 1)
            || text.contains("]:")
        {
            return None;
        }
        let (index, _) = doc.content().find_index(head, -1);
        let mut ranges = Vec::with_capacity(spans.len());
        let mut last_end = 0;
        for span in spans {
            let start = offsets.original(span.range.start);
            let end = offsets.original(span.range.end);
            if start < last_end {
                return None;
            }
            let line = text.get(start..end)?.trim_end_matches(['\r', '\n']);
            last_end = start + line.len();
            ranges.push(start..last_end);
        }
        Self::select(doc, index, text, ranges.into())
    }

    fn select(doc: &Node, index: usize, text: &str, ranges: Arc<[Range<usize>]>) -> Option<Self> {
        let Range { start, end } = *ranges.get(index)?;
        let line = text.get(start..end)?;
        let left = &text[..start];
        let right = &text[end..];
        if !(left.is_empty() || left.ends_with("\n\n") || left.ends_with("\r\n\r\n"))
            || !(matches!(right, "" | "\n" | "\r\n")
                || right.starts_with("\n\n")
                || right.starts_with("\r\n\r\n"))
            || !Self::standalone(doc.child(index), line)
        {
            return None;
        }
        Some(Self {
            doc: doc.clone(),
            index,
            suffix: right.len(),
            ranges,
        })
    }

    pub(super) fn for_block(&self, index: usize, previous: &str) -> Option<Cow<'_, Self>> {
        if index == self.index {
            return Some(Cow::Borrowed(self));
        }
        let mut ranges = self.ranges.clone();
        let old_end = ranges[self.index].end;
        let new_end = previous.len().checked_sub(self.suffix)?;
        if old_end != new_end {
            let ranges = Arc::make_mut(&mut ranges);
            ranges[self.index].end = new_end;
            for range in &mut ranges[self.index + 1..] {
                range.start = new_end + (range.start - old_end);
                range.end = new_end + (range.end - old_end);
            }
        }
        Self::select(&self.doc, index, previous, ranges).map(Cow::Owned)
    }

    // A single line starting as plain prose or an ATX heading cannot start a
    // container, definition, HTML block, code fence, front matter or table.
    fn standalone(node: &Node, line: &str) -> bool {
        !line.contains(['\r', '\n'])
            // Treat possible hard breaks at the end of a line in their original
            // context, rather than substituting end-of-input for a line ending.
            && !line.ends_with(['\\', ' ', '\t'])
            && match node.ty().name() {
                "heading" => line.starts_with('#'),
                "paragraph" => line.starts_with(char::is_alphabetic),
                _ => false,
            }
    }

    pub(super) fn validate_edit(
        &self,
        markdown: &MarkdownFormat,
        doc: &Node,
        previous: &str,
        candidate: &str,
    ) -> Option<Self> {
        if self.doc.child_count() != doc.child_count()
            || !self.doc.same_markup(doc)
            || self
                .doc
                .content()
                .iter()
                .zip(doc.content().iter())
                .enumerate()
                .any(|(i, (a, b))| i != self.index && !a.ptr_eq(b))
        {
            return None;
        }
        let line = candidate
            .strip_prefix(&previous[..self.ranges[self.index].start])?
            .strip_suffix(&previous[previous.len() - self.suffix..])?;
        let block = doc.child(self.index);
        if !block.same_markup(self.doc.child(self.index))
            || !Self::standalone(block, line)
            || line.contains("]:")
        {
            return None;
        }
        let (parsed, _) = markdown.parse_blocks(doc.schema(), line).ok()?;
        if parsed.child_count() != 1 || parsed.child(0) != block {
            return None;
        }
        Some(Self {
            doc: doc.clone(),
            ..self.clone()
        })
    }
}

/// Normalized offsets immediately after CRLF pairs. All other bytes retain
/// their relative positions, so LF files need no mapping table at all.
pub(super) struct OriginalOffsets(Vec<usize>);

impl OriginalOffsets {
    pub(super) fn original(&self, pos: usize) -> usize {
        pos + self.0.partition_point(|&after| after <= pos)
    }
}

pub(super) fn normalize_line_endings_with_map(
    source: &str,
) -> (Cow<'_, str>, OriginalOffsets, bool) {
    if !source.as_bytes().contains(&b'\r') {
        return (Cow::Borrowed(source), OriginalOffsets(Vec::new()), false);
    }
    let mut normalized = String::new();
    let mut offsets = Vec::new();
    let mut start = 0;
    for (at, _) in source.match_indices("\r\n") {
        if start == 0 {
            normalized.reserve(source.len());
        }
        normalized.push_str(&source[start..at]);
        normalized.push('\n');
        offsets.push(normalized.len());
        start = at + 2;
    }
    if offsets.is_empty() {
        return (Cow::Borrowed(source), OriginalOffsets(offsets), false);
    }
    normalized.push_str(&source[start..]);
    let mostly_crlf = offsets.len() * 2 >= normalized.matches('\n').count();
    (
        Cow::Owned(normalized),
        OriginalOffsets(offsets),
        mostly_crlf,
    )
}
