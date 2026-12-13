//! Canonical UTF-8 document buffer, selection, bounded undo/redo, and UTF-16 / word helpers.

use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// Maximum undoable steps retained per document.
pub const MAX_UNDO_ENTRIES: usize = 2_000;
/// Maximum combined delta bytes retained by undo history (newest step always retained).
pub const MAX_UNDO_BYTES: usize = 32 * 1024 * 1024;

/// Line ending style detected or requested for a document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
        }
    }

    pub fn detect(raw: &str) -> Self {
        if raw.contains("\r\n") {
            Self::Crlf
        } else {
            Self::Lf
        }
    }
}

/// Normalize incoming text to `\n` internally while detecting original line ending.
/// Lone `\r` is preserved or normalized cleanly; `\r\n` -> `\n`.
pub fn normalize_line_endings(raw: &str) -> (String, LineEnding) {
    let eol = LineEnding::detect(raw);
    if eol == LineEnding::Crlf {
        (raw.replace("\r\n", "\n"), LineEnding::Crlf)
    } else {
        (raw.to_owned(), LineEnding::Lf)
    }
}

/// Materialize internal `\n` source using the target `LineEnding` for disk persistence.
pub fn apply_line_ending(source: &str, eol: LineEnding) -> String {
    match eol {
        LineEnding::Lf => source.to_owned(),
        LineEnding::Crlf => {
            let mut out = String::with_capacity(source.len() + source.matches('\n').count());
            for ch in source.chars() {
                if ch == '\n' {
                    out.push_str("\r\n");
                } else {
                    out.push(ch);
                }
            }
            out
        }
    }
}

/// Compute `(start, old_end, new_end)` where `old[start..old_end]` replaced by
/// `new[start..new_end]` transforms `old` into `new`. Offsets lie on UTF-8 boundaries.
pub fn changed_span(old: &str, new: &str) -> (usize, usize, usize) {
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let max_suffix = old.len().min(new.len()) - start;
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    (start, old.len() - suffix, new.len() - suffix)
}

/// UTF-8 byte offsets into committed document source, preserving selection direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }

    pub fn clamped(self, source: &str) -> Self {
        Self {
            anchor: clamp_to_char_boundary(source, self.anchor),
            head: clamp_to_char_boundary(source, self.head),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub source: Arc<str>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    InvalidRange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoGroup {
    None,
    Insert,
    Delete,
}

#[derive(Clone, Debug)]
struct UndoEntry {
    start: usize,
    removed: String,
    inserted_len: usize,
    before_sel: Selection,
    after_sel: Selection,
    group: UndoGroup,
    timestamp_ms: u64,
}

impl UndoEntry {
    fn byte_cost(&self) -> usize {
        self.removed.len() + self.inserted_len
    }
}

/// Clamp `offset` to a valid UTF-8 char boundary in `s`.
pub fn clamp_to_char_boundary(s: &str, offset: usize) -> usize {
    let mut idx = offset.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

pub fn validate_range(s: &str, range: &Range<usize>) -> Result<(), EditError> {
    if range.start > range.end
        || range.end > s.len()
        || !s.is_char_boundary(range.start)
        || !s.is_char_boundary(range.end)
    {
        Err(EditError::InvalidRange)
    } else {
        Ok(())
    }
}

/// Convert UTF-8 byte offset to UTF-16 code unit offset.
pub fn byte_to_utf16(s: &str, byte_offset: usize) -> usize {
    let clamped = clamp_to_char_boundary(s, byte_offset);
    s[..clamped].encode_utf16().count()
}

/// Convert UTF-16 code unit offset to UTF-8 byte offset.
pub fn utf16_to_byte(s: &str, utf16_offset: usize) -> usize {
    let mut units = 0usize;
    for (idx, ch) in s.char_indices() {
        if units >= utf16_offset {
            return idx;
        }
        units += ch.len_utf16();
    }
    s.len()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharRunClass {
    Whitespace,
    Cjk,
    AsciiWord,
    Punct,
}

fn classify_char(ch: char) -> CharRunClass {
    if ch.is_whitespace() {
        CharRunClass::Whitespace
    } else if is_cjk(ch) {
        CharRunClass::Cjk
    } else if ch.is_alphanumeric() || ch == '_' {
        CharRunClass::AsciiWord
    } else {
        CharRunClass::Punct
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x20000..=0x2A6DF
            | 0xF900..=0xFAFF
            | 0x3040..=0x309F
            | 0x30A0..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

/// Previous grapheme boundary before `offset`.
pub fn prev_grapheme(s: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(s, offset);
    if offset == 0 {
        return 0;
    }
    s[..offset]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(idx, _)| idx)
}

/// Next grapheme boundary after `offset`.
pub fn next_grapheme(s: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(s, offset);
    if offset >= s.len() {
        return s.len();
    }
    let rest = &s[offset..];
    rest.graphemes(true)
        .next()
        .map_or(s.len(), |g| offset + g.len())
}

/// Move left by one word (skipping trailing whitespace, then traversing contiguous class run).
pub fn word_left(s: &str, offset: usize) -> usize {
    let mut pos = clamp_to_char_boundary(s, offset);
    if pos == 0 {
        return 0;
    }
    // Skip newlines/spaces first
    while pos > 0 {
        let prev = prev_grapheme(s, pos);
        let seg = &s[prev..pos];
        if seg.chars().all(char::is_whitespace) {
            pos = prev;
        } else {
            break;
        }
    }
    if pos == 0 {
        return 0;
    }
    let first_prev = prev_grapheme(s, pos);
    let target_class = s[first_prev..pos]
        .chars()
        .next()
        .map_or(CharRunClass::Punct, classify_char);
    pos = first_prev;
    while pos > 0 {
        let prev = prev_grapheme(s, pos);
        let cls = s[prev..pos]
            .chars()
            .next()
            .map_or(CharRunClass::Punct, classify_char);
        if cls == target_class {
            pos = prev;
        } else {
            break;
        }
    }
    pos
}

/// Move right by one word.
pub fn word_right(s: &str, offset: usize) -> usize {
    let mut pos = clamp_to_char_boundary(s, offset);
    if pos >= s.len() {
        return s.len();
    }
    while pos < s.len() {
        let next = next_grapheme(s, pos);
        if s[pos..next].chars().all(char::is_whitespace) {
            pos = next;
        } else {
            break;
        }
    }
    if pos >= s.len() {
        return s.len();
    }
    let first_next = next_grapheme(s, pos);
    let target_class = s[pos..first_next]
        .chars()
        .next()
        .map_or(CharRunClass::Punct, classify_char);
    pos = first_next;
    while pos < s.len() {
        let next = next_grapheme(s, pos);
        let cls = s[pos..next]
            .chars()
            .next()
            .map_or(CharRunClass::Punct, classify_char);
        if cls == target_class {
            pos = next;
        } else {
            break;
        }
    }
    pos
}

/// Word range around `offset` for double-click selection.
pub fn word_range_at(s: &str, offset: usize) -> Range<usize> {
    let pos = clamp_to_char_boundary(s, offset);
    if s.is_empty() {
        return 0..0;
    }
    let (probe_start, probe_end) = if pos < s.len() {
        (pos, next_grapheme(s, pos))
    } else {
        (prev_grapheme(s, pos), pos)
    };
    let cls = s[probe_start..probe_end]
        .chars()
        .next()
        .map_or(CharRunClass::Punct, classify_char);

    let mut start = probe_start;
    while start > 0 {
        let prev = prev_grapheme(s, start);
        let c = s[prev..start]
            .chars()
            .next()
            .map_or(CharRunClass::Punct, classify_char);
        if c == cls {
            start = prev;
        } else {
            break;
        }
    }
    let mut end = probe_end;
    while end < s.len() {
        let next = next_grapheme(s, end);
        let c = s[end..next]
            .chars()
            .next()
            .map_or(CharRunClass::Punct, classify_char);
        if c == cls {
            end = next;
        } else {
            break;
        }
    }
    start..end
}

/// Canonical document holding committed UTF-8 Markdown source (`\n` normalized internally),
/// original line ending preference, selection, and bounded undo/redo history.
#[derive(Clone, Debug)]
pub struct Document {
    source: String,
    cached_arc: Arc<str>,
    line_ending: LineEnding,
    selection: Selection,
    revision: u64,
    undo_stack: Vec<UndoEntry>,
    redo_stack: Vec<UndoEntry>,
    undo_bytes: usize,
}

impl Document {
    pub fn new(raw: impl AsRef<str>) -> Self {
        let (source, line_ending) = normalize_line_endings(raw.as_ref());
        let cached_arc: Arc<str> = Arc::from(source.as_str());
        Self {
            source,
            cached_arc,
            line_ending,
            selection: Selection::caret(0),
            revision: 1,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            undo_bytes: 0,
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn set_line_ending(&mut self, eol: LineEnding) {
        self.line_ending = eol;
    }

    /// Materialized bytes with the document's line ending style for disk saving.
    pub fn to_disk_string(&self) -> String {
        apply_line_ending(&self.source, self.line_ending)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn set_selection(&mut self, sel: Selection) {
        self.selection = sel.clamped(&self.source);
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            source: self.cached_arc.clone(),
            revision: self.revision,
        }
    }

    /// Replace `range` in committed source with `replacement`, updating selection and undo history.
    pub fn replace(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        new_sel: Selection,
        group: UndoGroup,
        timestamp_ms: u64,
    ) -> Result<(), EditError> {
        validate_range(&self.source, &range)?;
        let (norm_rep, _) = normalize_line_endings(replacement);
        let removed = self.source[range.clone()].to_owned();
        let before_sel = self.selection;

        if removed == norm_rep {
            self.selection = new_sel.clamped(&self.source);
            return Ok(());
        }

        self.source.replace_range(range.clone(), &norm_rep);
        self.revision = self.revision.saturating_add(1);
        self.cached_arc = Arc::from(self.source.as_str());
        self.selection = new_sel.clamped(&self.source);
        self.redo_stack.clear();

        let entry = UndoEntry {
            start: range.start,
            removed,
            inserted_len: norm_rep.len(),
            before_sel,
            after_sel: self.selection,
            group,
            timestamp_ms,
        };
        self.push_undo(entry);
        Ok(())
    }

    /// Replace entire document content in one undoable transaction (e.g., disk reload),
    /// adopting the line-ending convention of `new_raw`.
    pub fn replace_all_undoable(
        &mut self,
        new_raw: &str,
        new_sel: Selection,
        timestamp_ms: u64,
    ) -> bool {
        let (norm, eol) = normalize_line_endings(new_raw);
        self.line_ending = eol;
        self.replace_normalized_undoable(&norm, new_sel, timestamp_ms)
    }

    /// Replace normalized document content in one undoable transaction while preserving
    /// the document's active line-ending convention (used by Search & Replace All).
    pub fn replace_normalized_undoable(
        &mut self,
        norm: &str,
        new_sel: Selection,
        timestamp_ms: u64,
    ) -> bool {
        if norm == self.source {
            self.selection = new_sel.clamped(&self.source);
            return false;
        }
        let (start, old_end, new_end) = changed_span(&self.source, norm);
        let replacement = &norm[start..new_end];
        let _ = self.replace(
            start..old_end,
            replacement,
            new_sel,
            UndoGroup::None,
            timestamp_ms,
        );
        true
    }

    fn push_undo(&mut self, entry: UndoEntry) {
        const GROUP_WINDOW_MS: u64 = 800;

        if entry.group != UndoGroup::None
            && let Some(last) = self.undo_stack.last_mut()
        {
            let within_time =
                entry.timestamp_ms.saturating_sub(last.timestamp_ms) <= GROUP_WINDOW_MS;
            if within_time && last.group == entry.group {
                match entry.group {
                    UndoGroup::Insert
                        if entry.removed.is_empty()
                            && entry.start == last.start + last.inserted_len
                            && !last.inserted_ends_with_break(&self.source) =>
                    {
                        let old_cost = last.byte_cost();
                        last.inserted_len += entry.inserted_len;
                        last.after_sel = entry.after_sel;
                        last.timestamp_ms = entry.timestamp_ms;
                        self.undo_bytes = self.undo_bytes - old_cost + last.byte_cost();
                        self.trim_undo();
                        return;
                    }
                    UndoGroup::Delete
                        if entry.inserted_len == 0
                            && entry.start + entry.removed.len() == last.start =>
                    {
                        let old_cost = last.byte_cost();
                        let mut combined = entry.removed;
                        combined.push_str(&last.removed);
                        last.removed = combined;
                        last.start = entry.start;
                        last.after_sel = entry.after_sel;
                        last.timestamp_ms = entry.timestamp_ms;
                        self.undo_bytes = self.undo_bytes - old_cost + last.byte_cost();
                        self.trim_undo();
                        return;
                    }
                    _ => {}
                }
            }
        }

        self.undo_bytes += entry.byte_cost();
        self.undo_stack.push(entry);
        self.trim_undo();
    }

    fn trim_undo(&mut self) {
        while self.undo_stack.len() > 1
            && (self.undo_stack.len() > MAX_UNDO_ENTRIES || self.undo_bytes > MAX_UNDO_BYTES)
        {
            let dropped = self.undo_stack.remove(0);
            self.undo_bytes = self.undo_bytes.saturating_sub(dropped.byte_cost());
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo_stack.pop() else {
            return false;
        };
        self.undo_bytes = self.undo_bytes.saturating_sub(entry.byte_cost());
        let end = entry.start + entry.inserted_len;
        let current_inserted = self.source[entry.start..end].to_owned();
        self.source.replace_range(entry.start..end, &entry.removed);
        self.revision = self.revision.saturating_add(1);
        self.cached_arc = Arc::from(self.source.as_str());
        self.selection = entry.before_sel.clamped(&self.source);

        self.redo_stack.push(UndoEntry {
            start: entry.start,
            removed: current_inserted,
            inserted_len: entry.removed.len(),
            before_sel: entry.before_sel,
            after_sel: entry.after_sel,
            group: UndoGroup::None,
            timestamp_ms: entry.timestamp_ms,
        });
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        let end = entry.start + entry.inserted_len;
        let current_text = self.source[entry.start..end].to_owned();
        self.source.replace_range(entry.start..end, &entry.removed);
        self.revision = self.revision.saturating_add(1);
        self.cached_arc = Arc::from(self.source.as_str());
        self.selection = entry.after_sel.clamped(&self.source);

        let undo_entry = UndoEntry {
            start: entry.start,
            removed: current_text,
            inserted_len: entry.removed.len(),
            before_sel: entry.before_sel,
            after_sel: entry.after_sel,
            group: UndoGroup::None,
            timestamp_ms: entry.timestamp_ms,
        };
        self.undo_bytes += undo_entry.byte_cost();
        self.undo_stack.push(undo_entry);
        self.trim_undo();
        true
    }

    pub fn line_count(&self) -> usize {
        self.source.bytes().filter(|&b| b == b'\n').count() + 1
    }

    pub fn char_count(&self) -> usize {
        self.source.chars().filter(|c| !c.is_whitespace()).count()
    }

    pub fn line_col_at(&self, byte_offset: usize) -> (usize, usize) {
        let pos = clamp_to_char_boundary(&self.source, byte_offset);
        let prefix = &self.source[..pos];
        let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
        let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
        let col = prefix[line_start..].chars().count() + 1;
        (line, col)
    }

    pub fn line_range_at(&self, byte_offset: usize) -> Range<usize> {
        let pos = clamp_to_char_boundary(&self.source, byte_offset);
        let start = self.source[..pos].rfind('\n').map_or(0, |i| i + 1);
        let end = self.source[pos..]
            .find('\n')
            .map_or(self.source.len(), |i| pos + i);
        start..end
    }
}

impl UndoEntry {
    fn inserted_ends_with_break(&self, source: &str) -> bool {
        let end = (self.start + self.inserted_len).min(source.len());
        source[self.start..end].ends_with('\n')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crlf_is_detected_and_preserved_on_materialization() {
        let raw = "# 标题\r\n\r\n正文第一段\r\n";
        let doc = Document::new(raw);
        assert_eq!(doc.line_ending(), LineEnding::Crlf);
        assert_eq!(doc.source(), "# 标题\n\n正文第一段\n");
        assert_eq!(doc.to_disk_string(), raw);
    }

    #[test]
    fn utf16_roundtrip_handles_cjk_and_emoji_surrogate_pairs() {
        let text = "你好🦀Rust世界";
        for (byte_idx, _) in text.char_indices() {
            let u16_pos = byte_to_utf16(text, byte_idx);
            assert_eq!(utf16_to_byte(text, u16_pos), byte_idx);
        }
        assert_eq!(
            utf16_to_byte(text, byte_to_utf16(text, text.len())),
            text.len()
        );
    }

    #[test]
    fn undo_grouping_and_redo_preserve_selection() {
        let mut doc = Document::new("hello");
        doc.set_selection(Selection::caret(5));
        doc.replace(5..5, " ", Selection::caret(6), UndoGroup::Insert, 100)
            .unwrap();
        doc.replace(6..6, "w", Selection::caret(7), UndoGroup::Insert, 200)
            .unwrap();
        doc.replace(7..7, "orld", Selection::caret(11), UndoGroup::Insert, 300)
            .unwrap();
        assert_eq!(doc.source(), "hello world");
        assert!(doc.undo());
        assert_eq!(doc.source(), "hello");
        assert_eq!(doc.selection(), Selection::caret(5));
        assert!(doc.redo());
        assert_eq!(doc.source(), "hello world");
    }

    #[test]
    fn word_navigation_segments_cjk_and_ascii_runs() {
        let s = "Hello世界 Rust编程";
        let end = s.len();
        let p1 = word_left(s, end);
        assert_eq!(&s[p1..end], "编程");
        let p2 = word_left(s, p1);
        assert_eq!(&s[p2..p1], "Rust");
        let p3 = word_left(s, p2);
        assert_eq!(&s[p3..p2].trim(), &"世界");
    }

    #[test]
    fn changed_span_handles_multibyte_boundaries() {
        let old = "中文A测试";
        let new = "中文B测试";
        let (start, old_end, new_end) = changed_span(old, new);
        assert_eq!(&old[start..old_end], "A");
        assert_eq!(&new[start..new_end], "B");
    }
}
