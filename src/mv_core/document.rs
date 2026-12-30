use std::{
    fmt,
    ops::Range,
    sync::{Arc, OnceLock, Weak},
};

/// Most undoable changes a document retains.
pub const MAX_UNDO_ENTRIES: usize = 2_000;
/// Most text (removed plus inserted bytes) undo history retains; the newest
/// change is always kept, however large.
pub const MAX_UNDO_BYTES: usize = 32 * 1024 * 1024;

/// Where `new` differs from `old`: `(start, old_end, new_end)` such that
/// replacing `old[start..old_end]` with `new[start..new_end]` turns `old`
/// into `new`. Offsets lie on UTF-8 boundaries of both strings.
pub fn changed_span(old: &str, new: &str) -> (usize, usize, usize) {
    // Compare the unchanged bulk in slices (memcmp), then find the exact
    // byte only inside the first differing chunk. A local edit in a multi-MB
    // document otherwise compares almost every byte in a scalar loop.
    const CHUNK: usize = 256;
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut start = a
        .as_chunks::<CHUNK>()
        .0
        .iter()
        .zip(b.as_chunks::<CHUNK>().0)
        .take_while(|(a, b)| a == b)
        .count()
        * CHUNK;
    start += a[start..]
        .iter()
        .zip(&b[start..])
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let (a, b) = (&a[start..], &b[start..]);
    let mut suffix = a
        .as_rchunks::<CHUNK>()
        .1
        .iter()
        .rev()
        .zip(b.as_rchunks::<CHUNK>().1.iter().rev())
        .take_while(|(a, b)| a == b)
        .count()
        * CHUNK;
    suffix += a[..a.len() - suffix]
        .iter()
        .rev()
        .zip(b[..b.len() - suffix].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    (start, old.len() - suffix, new.len() - suffix)
}

/// UTF-8 byte offsets into the committed source, preserving selection direction.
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

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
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
    CompositionActive,
    NoComposition,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidRange => "range must be ordered and lie on UTF-8 boundaries",
            Self::CompositionActive => "finish or cancel composition before another edit",
            Self::NoComposition => "there is no active composition",
        })
    }
}

impl std::error::Error for EditError {}

#[derive(Clone, Debug)]
struct Change {
    start: usize,
    removed: String,
    inserted: String,
    before: Selection,
    after: Selection,
    history_marker: u64,
}

/// Preedit is deliberately separate from source and undo history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Composition {
    pub range: Range<usize>,
    pub text: String,
    /// Selection in the staged text, in UTF-8 bytes.
    pub selection: Selection,
}

/// A gap tracked through edits for a delayed insertion. Only the originating
/// document can resolve it. Dropping the last handle releases the request.
#[derive(Clone, Debug)]
pub(crate) struct InsertionAnchor(Arc<()>);

impl PartialEq for InsertionAnchor {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug)]
pub struct Document {
    source: String,
    line_starts: OnceLock<Vec<usize>>,
    metrics: OnceLock<DocumentMetrics>,
    net_words: i64,
    selection: Selection,
    revision: u64,
    /// An opaque checkpoint, set by the caller after a whole-document edit.
    /// It follows the undo branch even when different edits yield equal text.
    pub(crate) history_marker: u64,
    undo: Vec<Change>,
    redo: Vec<Change>,
    composition: Option<Composition>,
    anchors: Vec<(Weak<()>, usize)>,
}

impl Document {
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            line_starts: OnceLock::new(),
            metrics: OnceLock::new(),
            net_words: 0,
            selection: Selection::default(),
            revision: 0,
            history_marker: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            composition: None,
            anchors: Vec::new(),
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub(crate) fn anchor(&mut self, at: usize) -> Option<InsertionAnchor> {
        if self.composition.is_some() || !self.source.is_char_boundary(at) {
            return None;
        }
        self.anchors.retain(|(key, _)| key.strong_count() != 0);
        let anchor = InsertionAnchor(Arc::new(()));
        self.anchors.push((Arc::downgrade(&anchor.0), at));
        Some(anchor)
    }

    pub(crate) fn resolve_anchor(&self, anchor: &InsertionAnchor) -> Option<usize> {
        let key = Arc::downgrade(&anchor.0);
        self.anchors
            .iter()
            .find_map(|(k, at)| k.ptr_eq(&key).then_some(*at))
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn composition(&self) -> Option<&Composition> {
        self.composition.as_ref()
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The UI may group a continuous burst of typing. It supplies the timing
    /// policy; the model still verifies contiguous insertions and selections.
    pub fn coalesce_typing(&mut self) {
        if self.undo.len() < 2 || self.composition.is_some() {
            return;
        }
        let last = &self.undo[self.undo.len() - 1];
        let previous = &self.undo[self.undo.len() - 2];
        if !last.removed.is_empty()
            || last.inserted.is_empty()
            || last.history_marker != previous.history_marker
            || self.history_marker != last.history_marker
            || previous.inserted.is_empty()
            || last.start != previous.start + previous.inserted.len()
            || last.before != previous.after
        {
            return;
        }
        let last = self.undo.pop().unwrap();
        let previous = self.undo.last_mut().unwrap();
        previous.inserted.push_str(&last.inserted);
        previous.after = last.after;
    }

    /// Safe for save/recovery workers even while native input is composing.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            source: Arc::from(self.source.as_str()),
            revision: self.revision,
        }
    }

    pub fn select(&mut self, selection: Selection) -> Result<(), EditError> {
        self.ensure_idle()?;
        validate_range(&self.source, &selection.range())?;
        self.selection = selection;
        Ok(())
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) -> Result<bool, EditError> {
        let after = Selection::caret(range.start.saturating_add(text.len()));
        self.replace_and_select(range, text, after)
    }

    /// Structured commands may retain text after the insertion caret. Store the
    /// final selection in the same history entry so Redo restores it precisely.
    pub fn replace_and_select(
        &mut self,
        range: Range<usize>,
        text: &str,
        after: Selection,
    ) -> Result<bool, EditError> {
        self.ensure_idle()?;
        validate_range(&self.source, &range)?;
        let inserted_end = range.start + text.len();
        let new_len = self.source.len() - range.len() + text.len();
        let valid_offset = |at| {
            if at < range.start {
                self.source.is_char_boundary(at)
            } else if at <= inserted_end {
                text.is_char_boundary(at - range.start)
            } else if at <= new_len {
                self.source.is_char_boundary(at - text.len() + range.len())
            } else {
                false
            }
        };
        if !valid_offset(after.anchor) || !valid_offset(after.head) {
            return Err(EditError::InvalidRange);
        }
        if self.source[range.clone()] == *text {
            self.selection = after;
            return Ok(false);
        }
        let change = Change {
            start: range.start,
            removed: self.source[range.clone()].to_owned(),
            inserted: text.to_owned(),
            before: self.selection,
            after,
            history_marker: self.history_marker,
        };
        self.apply_change(range, text);
        self.selection = after;
        self.revision += 1;
        self.undo.push(change);
        self.redo.clear();
        self.trim_history();
        Ok(true)
    }

    /// Source view and its status bar share the same byte offsets. Keep the
    /// index lazy for tabs that only use the visual editor.
    pub fn line_starts(&self) -> &[usize] {
        self.line_starts.get_or_init(|| {
            std::iter::once(0)
                .chain(self.source.match_indices('\n').map(|(i, _)| i + 1))
                .collect()
        })
    }

    pub(crate) fn seed_metrics(&self, metrics: DocumentMetrics) {
        let _ = self.metrics.set(metrics);
    }

    pub(crate) fn stats_and_crlf(&self) -> (DocumentStats, bool) {
        let m = self
            .metrics
            .get_or_init(|| DocumentMetrics::measure(&self.source));
        (m.stats, m.crlf > 0)
    }

    pub(crate) fn net_words(&self) -> i64 {
        self.net_words
    }

    fn apply_change(&mut self, range: Range<usize>, text: &str) {
        // Leave the gap before new typing at the same position. A destructive
        // edit touching either side makes its intended location ambiguous.
        self.anchors.retain_mut(|(key, at)| {
            if key.strong_count() == 0
                || (!range.is_empty() && (range.start..=range.end).contains(at))
            {
                return false;
            }
            if range.end < *at {
                *at = *at - range.len() + text.len();
            }
            true
        });
        // Word boundaries can change on either side of an edit. Going one
        // character beyond any run of apostrophes/dashes captures both the
        // previous word state and the next word start, including CRLF splits.
        let joiner = |ch: char| matches!(ch, '\'' | '-' | '’');
        let left = self.source[..range.start]
            .char_indices()
            .rev()
            .find(|(_, ch)| !joiner(*ch))
            .map_or(0, |(i, _)| i);
        let right = self.source[range.end..]
            .char_indices()
            .find(|(_, ch)| !joiner(*ch))
            .map_or(self.source.len(), |(i, ch)| range.end + i + ch.len_utf8());
        let before = DocumentMetrics::measure(&self.source[left..right]);
        let new_right = right - range.len() + text.len();
        if let Some(starts) = self.line_starts.get_mut() {
            // Each nonzero offset belongs to the newline immediately before
            // it, so the affected starts are in (range.start, range.end].
            let first = starts.partition_point(|&at| at <= range.start);
            let end = starts.partition_point(|&at| at <= range.end);
            if text.len() != range.len() {
                for offset in &mut starts[end..] {
                    *offset = *offset - range.len() + text.len();
                }
            }
            if first != end || text.contains('\n') {
                let inserted = text.match_indices('\n').map(|(i, _)| range.start + i + 1);
                starts.splice(first..end, inserted);
            }
        }
        self.source.replace_range(range, text);
        let after = DocumentMetrics::measure(&self.source[left..new_right]);
        self.net_words += after.stats.words as i64 - before.stats.words as i64;
        if let Some(metrics) = self.metrics.get_mut() {
            let s = &mut metrics.stats;
            s.cjk_chars = s.cjk_chars - before.stats.cjk_chars + after.stats.cjk_chars;
            s.latin_words = s.latin_words - before.stats.latin_words + after.stats.latin_words;
            s.chars_no_space =
                s.chars_no_space - before.stats.chars_no_space + after.stats.chars_no_space;
            s.words = s.cjk_chars + s.latin_words;
            s.read_minutes = read_minutes(s.cjk_chars, s.latin_words);
            metrics.crlf = metrics.crlf - before.crlf + after.crlf;
        }
    }

    fn trim_history(&mut self) {
        let mut bytes = 0usize;
        let mut keep = 0usize;
        for change in self.undo.iter().rev() {
            bytes = bytes.saturating_add(change.removed.len() + change.inserted.len());
            if keep >= MAX_UNDO_ENTRIES || (keep > 0 && bytes > MAX_UNDO_BYTES) {
                break;
            }
            keep += 1;
        }
        let drop = self.undo.len() - keep;
        if drop > 0 {
            self.undo.drain(..drop);
        }
    }

    pub fn replace_selection(&mut self, text: &str) -> Result<bool, EditError> {
        self.replace(self.selection.range(), text)
    }

    /// Undo cancels uncommitted input first, without undoing earlier writing.
    pub fn undo(&mut self) -> bool {
        if self.cancel_composition() {
            return true;
        }
        let Some(mut change) = self.undo.pop() else {
            return false;
        };
        self.anchors.clear();
        self.apply_change(
            change.start..change.start + change.inserted.len(),
            &change.removed,
        );
        self.selection = change.before;
        std::mem::swap(&mut self.history_marker, &mut change.history_marker);
        self.revision += 1;
        self.redo.push(change);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.cancel_composition() {
            return true;
        }
        let Some(mut change) = self.redo.pop() else {
            return false;
        };
        self.anchors.clear();
        self.apply_change(
            change.start..change.start + change.removed.len(),
            &change.inserted,
        );
        self.selection = change.after;
        std::mem::swap(&mut self.history_marker, &mut change.history_marker);
        self.revision += 1;
        self.undo.push(change);
        true
    }

    pub fn begin_composition(&mut self, range: Range<usize>) -> Result<(), EditError> {
        self.ensure_idle()?;
        validate_range(&self.source, &range)?;
        self.composition = Some(Composition {
            range,
            text: String::new(),
            selection: Selection::default(),
        });
        Ok(())
    }

    pub fn update_composition(
        &mut self,
        text: &str,
        selection: Selection,
    ) -> Result<(), EditError> {
        validate_range(text, &selection.range())?;
        let composition = self.composition.as_mut().ok_or(EditError::NoComposition)?;
        composition.text = text.to_owned();
        composition.selection = selection;
        Ok(())
    }

    /// A platform commit is one source transaction regardless of preedit count.
    pub fn commit_composition(&mut self, text: &str) -> Result<bool, EditError> {
        let composition = self.composition.take().ok_or(EditError::NoComposition)?;
        self.replace(composition.range, text)
    }

    pub fn cancel_composition(&mut self) -> bool {
        self.composition.take().is_some()
    }

    fn ensure_idle(&self) -> Result<(), EditError> {
        if self.composition.is_some() {
            Err(EditError::CompositionActive)
        } else {
            Ok(())
        }
    }
}

pub fn validate_range(text: &str, range: &Range<usize>) -> Result<(), EditError> {
    if range.start <= range.end
        && range.end <= text.len()
        && text.is_char_boundary(range.start)
        && text.is_char_boundary(range.end)
    {
        Ok(())
    } else {
        Err(EditError::InvalidRange)
    }
}

/// Platform UTF-16 offsets may fall inside a surrogate pair. Snap down for a
/// start/caret and up for a range end, so no operation splits an emoji.
pub fn utf16_to_byte(text: &str, offset: usize, round_up: bool) -> usize {
    utf16_position(text, offset, round_up).0
}

fn utf16_position(text: &str, offset: usize, round_up: bool) -> (usize, usize) {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units == offset {
            return (byte, units);
        }
        let next = units + ch.len_utf16();
        if next > offset {
            return if round_up {
                (byte + ch.len_utf8(), next)
            } else {
                (byte, units)
            };
        }
        units = next;
    }
    (text.len(), units)
}

/// Resolve a native request to both its byte span and actual UTF-16 span.
/// Clamp invalid offsets, keeping a caret inside a surrogate pair collapsed.
pub(crate) fn native_text_range(text: &str, range: Range<usize>) -> (Range<usize>, Range<usize>) {
    let (start, from) = utf16_position(text, range.start, false);
    if range.is_empty() {
        return (start..start, from..from);
    }
    let (bytes, units) = utf16_position(&text[start..], range.end - from, true);
    (start..start + bytes, from..from + units)
}

pub fn byte_to_utf16(text: &str, byte: usize) -> Result<usize, EditError> {
    validate_range(text, &(byte..byte))?;
    Ok(text[..byte].encode_utf16().count())
}

/// Editorial document statistics following CJK + Latin writing conventions
/// (each CJK ideograph counts as 1 word; each contiguous Latin/numeric token counts as 1 word).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocumentStats {
    pub words: usize,
    pub cjk_chars: usize,
    pub latin_words: usize,
    pub chars_no_space: usize,
    pub read_minutes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DocumentMetrics {
    stats: DocumentStats,
    crlf: usize,
}
impl DocumentMetrics {
    pub(crate) fn measure(text: &str) -> Self {
        Self {
            stats: count_document_stats(text),
            crlf: text.matches("\r\n").count(),
        }
    }
}

fn read_minutes(cjk: usize, words: usize) -> usize {
    ((cjk as f32 / 300.0) + (words as f32 / 220.0)).ceil() as usize
}

#[inline]
fn is_cjk_word_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x309F // Hiragana
            | 0x30A0..=0x30FF // Katakana
            | 0x3400..=0x4DBF // CJK Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0x20000..=0x2EBEF // CJK Extensions B-F
    )
}

pub fn count_document_stats(text: &str) -> DocumentStats {
    let mut cjk_chars = 0usize;
    let mut latin_words = 0usize;
    let mut chars_no_space = 0usize;
    let mut in_latin = false;

    for ch in text.chars() {
        if !ch.is_whitespace() {
            chars_no_space += 1;
        }
        if is_cjk_word_char(ch) {
            cjk_chars += 1;
            in_latin = false;
        } else if ch.is_alphanumeric() {
            if !in_latin {
                latin_words += 1;
                in_latin = true;
            }
        } else if (ch == '\'' || ch == '-' || ch == '’') && in_latin {
            // Keep contractions & hyphenated words (e.g. "don't", "local-first") as one word.
        } else {
            in_latin = false;
        }
    }

    let words = cjk_chars + latin_words;
    let read_minutes = read_minutes(cjk_chars, latin_words);
    DocumentStats {
        words,
        cjk_chars,
        latin_words,
        chars_no_space,
        read_minutes,
    }
}

/// Display-only CJK/Latin auto-spacing helper (inserts a delicate Unicode Hair Space
/// `U+200A` at CJK ↔ ASCII-alphanumeric boundaries for rendered display surfaces only;
/// NEVER used to mutate canonical Markdown source bytes).
pub fn format_cjk_latin_display_spacing(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev: Option<char> = None;
    for ch in text.chars() {
        if let Some(p) = prev {
            let cjk_to_ascii = is_cjk_word_char(p) && ch.is_ascii_alphanumeric();
            let ascii_to_cjk = p.is_ascii_alphanumeric() && is_cjk_word_char(ch);
            if cjk_to_ascii || ascii_to_cjk {
                out.push('\u{200A}');
            }
        }
        out.push(ch);
        prev = Some(ch);
    }
    out
}

#[cfg(test)]
mod anchor_tests {
    use super::*;

    #[test]
    fn anchors_do_not_edit_text_and_only_follow_unambiguous_changes_in_the_owner() {
        let mut doc = Document::new("正文");
        assert!(doc.anchor(1).is_none());
        let gap = doc.anchor(3).unwrap();
        let other = Document::new("正文");
        assert!(other.resolve_anchor(&gap).is_none());
        assert!(!doc.can_undo());
        assert_eq!(doc.snapshot().source.as_ref(), "正文");
        doc.replace(0..0, "前").unwrap();
        doc.replace(6..6, "中").unwrap();
        doc.replace(12..12, "后").unwrap();
        assert_eq!(doc.resolve_anchor(&gap), Some(6));
        doc.replace(0..3, "").unwrap();
        assert_eq!(doc.resolve_anchor(&gap), Some(3));
        doc.replace(0..6, "新").unwrap();
        assert!(doc.resolve_anchor(&gap).is_none());
    }

    #[test]
    fn anchors_expire_on_undo_redo_or_request_drop() {
        let mut doc = Document::new("abc");
        doc.replace(3..3, "def").unwrap();
        let first = doc.anchor(1).unwrap();
        assert!(doc.undo());
        assert!(doc.resolve_anchor(&first).is_none());
        let second = doc.anchor(2).unwrap();
        assert!(doc.redo());
        assert!(doc.resolve_anchor(&second).is_none());
        drop(doc.anchor(3));
        doc.replace(0..0, "!").unwrap();
        assert!(doc.anchors.is_empty());
    }
}

#[cfg(test)]
mod stats_tests {
    use super::*;

    #[test]
    fn incremental_counts_match_full_scan_on_insert_delete_undo_and_redo() {
        for initial in [
            "",
            "it's a--b 'hello-’world'\r\n中1句",
            "汉字—A🌱\n\r\nabc",
            "--’x---y\r\n\r",
            "中文’---W",
        ] {
            let offsets: Vec<_> = initial
                .char_indices()
                .map(|(i, _)| i)
                .chain([initial.len()])
                .collect();
            for &a in &offsets {
                for &b in offsets.iter().filter(|&&i| i >= a) {
                    for insert in [
                        "",
                        "\r",
                        "\n",
                        "one",
                        "’",
                        "1-’2",
                        "中文\n",
                        "\r\n’--",
                        "🌱🍃",
                    ] {
                        let mut doc = Document::new(initial);
                        let initial_words = doc.stats_and_crlf().0.words as i64;
                        let check = |d: &Document| {
                            let m = DocumentMetrics::measure(d.source());
                            assert_eq!(
                                d.stats_and_crlf(),
                                (m.stats, m.crlf > 0),
                                "{initial:?} {a}..{b} -> {insert:?}"
                            );
                            assert_eq!(d.net_words(), m.stats.words as i64 - initial_words);
                        };
                        if doc.replace(a..b, insert).unwrap() {
                            check(&doc);
                            assert!(doc.undo());
                            check(&doc);
                            assert!(doc.redo());
                            check(&doc);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn indexed_lines_follow_newline_edits_and_history() {
        let mut doc = Document::new("中\r\nab\n\n🙂\n");
        let check = |doc: &Document| {
            let mut expected = vec![0];
            for (i, b) in doc.source().bytes().enumerate() {
                if b == b'\n' {
                    expected.push(i + 1);
                }
            }
            assert_eq!(doc.line_starts(), expected);
        };
        check(&doc);
        for (range, text) in [(5..5, "\n好"), (3..9, "\r\n"), (0..5, "Z\n\n"), (1..3, "")] {
            doc.replace(range, text).unwrap();
            check(&doc);
        }
        while doc.undo() {
            check(&doc);
        }
        while doc.redo() {
            check(&doc);
        }
    }

    #[test]
    fn changed_span_matches_byte_reference_at_chunk_and_utf8_edges() {
        for n in [0, 1, 254, 255, 256, 257, 511, 512, 8192] {
            let prefix = "x".repeat(n);
            let suffix = "y".repeat(n + 1);
            for (a, b) in [
                ("中", "文"),
                ("🙂", "🙃"),
                ("abc", "ab"),
                ("", "z"),
                ("", ""),
            ] {
                let old = format!("{prefix}{a}{suffix}");
                let new = format!("{prefix}{b}{suffix}");
                let (start, end_old, end_new) = changed_span(&old, &new);
                let mut rebuilt = old.clone();
                rebuilt.replace_range(start..end_old, &new[start..end_new]);
                assert_eq!(rebuilt, new);
                if a == b {
                    assert_eq!((start, end_old, end_new), (old.len(), old.len(), old.len()));
                } else {
                    assert_eq!(start, n + if a == "abc" { 2 } else { 0 });
                    assert_eq!(end_old, n + a.len());
                    assert_eq!(end_new, n + b.len());
                }
            }
        }
    }

    #[test]
    fn cjk_latin_display_spacing_inserts_hair_space_only_at_boundaries() {
        assert_eq!(
            format_cjk_latin_display_spacing("使用Rust编写Markdown编辑器"),
            "使用\u{200A}Rust\u{200A}编写\u{200A}Markdown\u{200A}编辑器"
        );
        // Existing spaces and pure ASCII/CJK stay untouched.
        assert_eq!(
            format_cjk_latin_display_spacing("使用 Rust 编写"),
            "使用 Rust 编写"
        );
        assert_eq!(format_cjk_latin_display_spacing("hello 123"), "hello 123");
    }

    #[test]
    fn counts_cjk_latin_and_mixed_prose_accurately() {
        assert_eq!(count_document_stats(""), DocumentStats::default());

        let mixed = count_document_stats("MarkType 是一款 local-first 的 Rust Markdown 编辑器。");
        assert_eq!(mixed.cjk_chars, 7); // 是 一 款 的 编 辑 器
        assert_eq!(mixed.latin_words, 4); // MarkType, local-first, Rust, Markdown
        assert_eq!(mixed.words, 11);
        assert_eq!(mixed.read_minutes, 1);

        let en = count_document_stats("Hello world! Don't panic — write clean Rust.");
        assert_eq!(en.cjk_chars, 0);
        assert_eq!(en.latin_words, 7);
        assert_eq!(en.words, 7);
    }
}
