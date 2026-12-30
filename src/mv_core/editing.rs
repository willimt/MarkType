//! The native text-service adapter. UTF-16 belongs at the platform boundary;
//! everything below it uses validated UTF-8 source offsets.
use crate::mv_core::{
    document::{Document, EditError, Selection, Snapshot, byte_to_utf16, native_text_range},
    projection::Projection,
};
use std::{borrow::Cow, ops::Range, sync::OnceLock};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

mod table_sort;
pub(crate) use table_sort::table_order;

pub struct Editor {
    pub document: Document,
    projection: OnceLock<Projection>,
    source_mode: bool,
    staged: Option<Stage>,
}

struct Stage {
    original: Selection,
    text: String,
    selection: Selection,
}

/// The content excludes its terminator. Whole-line deletion consumes that
/// terminator, or the preceding one when the last line has none of its own.
pub(crate) struct SourceLine {
    pub content: Range<usize>,
    pub deletion: Range<usize>,
    pub ending: &'static str,
}

/// Only ASCII punctuation is paired. These tokens occupy a single byte in
/// source and a single UTF-16 unit in the structured document.
pub(crate) enum PairAction {
    Wrap(&'static str),
    Skip,
}

pub(crate) fn pair_action(
    typed: &str,
    selected: bool,
    adjacent: impl FnOnce() -> (Option<char>, Option<char>),
) -> Option<PairAction> {
    let close = match typed {
        "(" => ")",
        "[" => "]",
        "{" => "}",
        "\"" => "\"",
        "`" => "`",
        ")" | "]" | "}" => "",
        _ => return None,
    };
    if !selected {
        let (prev, next) = adjacent();
        if (close.is_empty() || typed == close) && next == typed.chars().next() {
            return Some(PairAction::Skip);
        }
        // Allow literal escapes and triple-backtick fences.
        if prev == Some('\\')
            || (typed == "`" && prev == Some('`'))
            || next.is_some_and(|c| close.starts_with(c))
        {
            return None;
        }
    }
    (!close.is_empty()).then_some(PairAction::Wrap(close))
}

/// Keep a lone CR literal. Only the position inside a CRLF pair is invalid
/// as a visible caret stop.
pub(crate) fn line_content_end(text: &str, at: usize) -> usize {
    if at > 0 && text.as_bytes().get(at - 1..=at) == Some(b"\r\n") {
        at - 1
    } else {
        at
    }
}

pub(crate) fn source_line(text: &str, head: usize) -> SourceLine {
    let start = text[..head].rfind('\n').map_or(0, |at| at + 1);
    let lf = text[head..].find('\n').map_or(text.len(), |i| head + i);
    let end = line_content_end(text, lf);
    let deletion = if lf < text.len() {
        start..lf + 1
    } else {
        line_content_end(text, start.saturating_sub(1))..end
    };
    let ending = if end < lf || (lf == text.len() && text[..start].ends_with("\r\n")) {
        "\r\n"
    } else {
        "\n"
    };
    SourceLine {
        content: start..end,
        deletion,
        ending,
    }
}

impl Editor {
    pub fn new(source: impl Into<String>) -> Self {
        let document = Document::new(source);
        let projection = OnceLock::new();
        Self {
            document,
            projection,
            source_mode: false,
            staged: None,
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        self.document.snapshot()
    }
    pub fn source_mode(&self) -> bool {
        self.source_mode
    }
    pub fn can_open_slash(&self) -> bool {
        if self.source_mode || self.staged.is_some() || !self.selection().range().is_empty() {
            return false;
        }
        let source = self.document.source();
        let at = self.document.selection().head;
        let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
        if !source[start..at].is_empty() {
            return false;
        }
        let options = pulldown_cmark::Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
            | pulldown_cmark::Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS;
        !pulldown_cmark::Parser::new_ext(source, options)
            .into_offset_iter()
            .any(|(event, range)| {
                matches!(
                    event,
                    pulldown_cmark::Event::Start(
                        pulldown_cmark::Tag::CodeBlock(_) | pulldown_cmark::Tag::MetadataBlock(_)
                    )
                ) && range.start <= at
                    && at < range.end
            })
    }
    pub fn projection(&self) -> &Projection {
        self.projection
            .get_or_init(|| Projection::new(&self.document))
    }
    pub fn committed_display_offset(&self, at: usize, end: bool) -> usize {
        if let Some(stage) = &self.staged {
            let marked = self.marked_range().unwrap();
            let original = stage.original.range();
            // An IME can briefly clear the candidate before committing. Both
            // ends then share one display offset but still bracket the entire
            // original selection in the committed text.
            if marked.is_empty() && at == marked.start && end {
                original.end
            } else if at <= marked.start {
                at
            } else if at >= marked.end {
                at - marked.len() + original.len()
            } else if end {
                original.end
            } else {
                original.start
            }
        } else {
            at
        }
    }
    pub fn heading_at(&self, at: usize) -> u8 {
        if self.source_mode {
            return 0;
        }
        let at = self.committed_display_offset(at, false);
        let lines = self.projection().lines();
        let index = lines
            .partition_point(|l| l.visible.start <= at)
            .saturating_sub(1);
        lines.get(index).map_or(0, |l| l.heading)
    }
    pub fn block_at(&self, at: usize) -> crate::mv_core::markdown::Block {
        if self.source_mode {
            return crate::mv_core::markdown::Block::Paragraph;
        }
        let at = self.committed_display_offset(at, false);
        let lines = self.projection().lines();
        let index = lines
            .partition_point(|l| l.visible.start <= at)
            .saturating_sub(1);
        lines.get(index).map_or_default(|l| l.block.clone())
    }
    pub fn styled_ranges(
        &self,
        range: Range<usize>,
    ) -> Vec<(Range<usize>, crate::mv_core::markdown::Style)> {
        use crate::mv_core::markdown::Style;
        if self.source_mode {
            return vec![(range, Style::default())];
        }
        let shown = |at: usize, end: bool| {
            if let Some(stage) = &self.staged {
                let original = stage.original.range();
                if at <= original.start {
                    at
                } else if at >= original.end {
                    at - original.len() + stage.text.len()
                } else if end {
                    original.start + stage.text.len()
                } else {
                    original.start
                }
            } else {
                at
            }
        };
        let spans = self
            .projection()
            .styles_for(
                self.committed_display_offset(range.start, false)
                    ..self.committed_display_offset(range.end, true),
            )
            .filter_map(|s| {
                let r = shown(s.visible.start, false).max(range.start)
                    ..shown(s.visible.end, true).min(range.end);
                (r.start < r.end).then_some((r, &s.style))
            })
            .collect::<Vec<_>>();
        let mut cuts = vec![range.start, range.end];
        for (r, _) in &spans {
            cuts.extend([r.start, r.end]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        cuts.windows(2)
            .map(|cut| {
                let mut style = Style::default();
                for (r, s) in &spans {
                    if r.start <= cut[0] && cut[0] < r.end {
                        style.bold |= s.bold;
                        style.italic |= s.italic;
                        style.strike |= s.strike;
                        style.code |= s.code;
                        style.math |= s.math;
                        if s.link.is_some() {
                            style.link = s.link.clone();
                        }
                    }
                }
                (cut[0]..cut[1], style)
            })
            .collect()
    }
    pub fn toggle_task(&mut self, range: Range<usize>) -> Result<bool, EditError> {
        self.cancel_composition();
        crate::mv_core::document::validate_range(self.document.source(), &range)?;
        let checked = &self.document.source()[range.clone()] != "[ ]";
        let selection = self.document.selection();
        let result =
            self.document
                .replace_and_select(range, if checked { "[ ]" } else { "[x]" }, selection);
        self.reproject();
        result
    }
    pub fn indent(&mut self, outdent: bool, tab_size: u8) {
        self.cancel_composition();
        let selection = self.document.selection();
        let range = selection.range();
        let source = self.document.source();
        let start = source[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let end = if !range.is_empty() && source[..range.end].ends_with('\n') {
            range.end
        } else {
            source[range.end..]
                .find('\n')
                .map_or(source.len(), |i| range.end + i + 1)
        };
        let spaces = if tab_size == 4 { "    " } else { "  " };
        let mut next = String::new();
        let mut at = start;
        let mut edits = vec![];
        for line in source[start..end].split_inclusive('\n') {
            let quote = line.starts_with('>')
                && matches!(
                    self.projection()
                        .syntax
                        .block(source, at, at + line.trim_end_matches(['\r', '\n']).len())
                        .0,
                    crate::mv_core::markdown::Block::Quote { .. }
                );
            let prefix = if quote { "> " } else { spaces };
            let removed = if outdent {
                if quote {
                    1 + usize::from(line.starts_with("> "))
                } else if line.starts_with('\t') {
                    1
                } else {
                    line.bytes()
                        .take_while(|b| *b == b' ')
                        .count()
                        .min(prefix.len())
                }
            } else {
                0
            };
            if !outdent {
                next.push_str(prefix);
            }
            next.push_str(&line[removed..]);
            edits.push((at, removed, if outdent { 0 } else { prefix.len() }));
            at += line.len();
        }
        if start == end && !outdent {
            next.push_str(spaces);
            edits.push((start, 0, spaces.len()));
        }
        let map = |at: usize| {
            let mut delta: isize = 0;
            for (pos, removed, added) in &edits {
                if at >= *pos {
                    delta += *added as isize - (at - *pos).min(*removed) as isize;
                }
            }
            (at as isize + delta).max(0) as usize
        };
        let _ = self.document.replace_and_select(
            start..end,
            &next,
            Selection {
                anchor: map(selection.anchor),
                head: map(selection.head),
            },
        );
        self.reproject();
    }
    pub fn code_language(&mut self, index: usize, language: &str) -> Result<(), String> {
        if language.len() > 40
            || !language
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_+-.#".contains(c))
        {
            return Err("语言名称只能包含字母、数字及 _ + - . #".into());
        }
        self.cancel_composition();
        let code = self
            .projection()
            .syntax
            .codes
            .get(index)
            .ok_or("代码块已改变，请重新选择")?
            .clone();
        let source = self.document.source();
        let raw = &source[code.opening.clone()];
        let start = code.opening.start + raw.len() - raw.trim_start_matches(' ').len() + code.count;
        let end = code.opening.end - if raw.ends_with("\r\n") { 2 } else { 1 };
        let selection = self.document.selection();
        let map = |at: usize| {
            if at >= end {
                at - (end - start) + language.len()
            } else {
                at.min(start)
            }
        };
        self.document
            .replace_and_select(
                start..end,
                language,
                Selection {
                    anchor: map(selection.anchor),
                    head: map(selection.head),
                },
            )
            .map_err(|e| e.to_string())?;
        self.reproject();
        Ok(())
    }
    pub fn continue_code(&mut self, index: usize) {
        self.cancel_composition();
        if let Some(code) = self.projection().syntax.codes.get(index).cloned() {
            let eol = if self.document.source().contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let mut at = code.full.end;
            if self.document.source()[at..].starts_with("\r\n") {
                at += 2;
            } else if self.document.source()[at..].starts_with('\n') {
                at += 1;
            }
            let text = if code.closing.is_empty() {
                format!(
                    "{eol}{}{eol}{eol}",
                    code.delimiter.to_string().repeat(code.count)
                )
            } else if self.document.source()[..at].ends_with('\n') {
                eol.into()
            } else {
                format!("{eol}{eol}")
            };
            let _ = self.document.replace(at..at, &text);
            self.reproject();
        }
    }
    pub fn select_native(&mut self, selection: Selection) -> Result<(), EditError> {
        crate::mv_core::document::validate_range(&self.display_text(), &selection.range())?;
        if let Some(marked) = self.marked_range()
            && selection.range().start >= marked.start
            && selection.range().end <= marked.end
        {
            let stage = self.staged.as_mut().unwrap();
            stage.selection = Selection {
                anchor: selection.anchor - marked.start,
                head: selection.head - marked.start,
            };
            self.document
                .update_composition(&stage.text, stage.selection)?;
            return Ok(());
        }
        let original = Selection {
            anchor: self.committed_display_offset(selection.anchor, false),
            head: self.committed_display_offset(selection.head, true),
        };
        self.select(original)
    }
    pub fn committed_text(&self) -> &str {
        if self.source_mode {
            self.document.source()
        } else {
            self.projection().text()
        }
    }
    pub fn display_text(&self) -> Cow<'_, str> {
        let mut text = Cow::Borrowed(self.committed_text());
        if let Some(stage) = &self.staged {
            text.to_mut()
                .replace_range(stage.original.range(), &stage.text);
        }
        text
    }
    pub fn text(&self) -> String {
        self.display_text().into_owned()
    }
    /// Only committed byte offsets can index the source. During IME preedit
    /// the display caret may be beyond EOF or inside a UTF-8 character in
    /// the original source. Leave the candidate and its replacement untouched.
    pub(crate) fn selected_source_text(&self) -> Option<&str> {
        if self.staged.is_some() {
            return None;
        }
        self.document
            .source()
            .get(self.document.selection().range())
    }

    /// Text to copy and the range to remove for a cut. An empty selection
    /// normally copies a line, but preedit is never an empty selection.
    pub(crate) fn source_clipboard(&self) -> Option<(&str, Range<usize>)> {
        let selected = self.selected_source_text()?;
        let selection = self.document.selection();
        if !selected.is_empty() {
            return Some((selected, selection.range()));
        }
        let text = self.document.source();
        let line = source_line(text, selection.head);
        if line.content.is_empty() {
            return None;
        }
        Some((&text[line.content], line.deletion))
    }

    pub fn selection(&self) -> Selection {
        if let Some(stage) = &self.staged {
            let start = stage.original.range().start;
            return Selection {
                anchor: start + stage.selection.anchor,
                head: start + stage.selection.head,
            };
        }
        let source = self.document.selection();
        if self.source_mode {
            source
        } else {
            Selection {
                anchor: self.projection().visible_offset(source.anchor).unwrap_or(0),
                head: self.projection().visible_offset(source.head).unwrap_or(0),
            }
        }
    }
    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.staged
            .as_ref()
            .map(|s| s.original.range().start..s.original.range().start + s.text.len())
    }
    pub fn utf16_range(&self, range: Range<usize>) -> Range<usize> {
        let text = self.display_text();
        byte_to_utf16(&text, range.start).unwrap_or(0)..byte_to_utf16(&text, range.end).unwrap_or(0)
    }
    pub fn byte_range(&self, range: Range<usize>) -> Range<usize> {
        native_text_range(&self.display_text(), range).0
    }
    pub fn select(&mut self, selection: Selection) -> Result<(), EditError> {
        self.cancel_composition();
        self.document.select(if self.source_mode {
            if selection.anchor == selection.head {
                Selection::caret(line_content_end(self.document.source(), selection.head))
            } else {
                selection
            }
        } else {
            self.projection().source_selection(selection)?
        })
    }
    pub fn replace(&mut self, selection: Selection, text: &str) -> Result<bool, EditError> {
        self.cancel_composition();
        let result = if self.source_mode {
            self.document.select(selection)?;
            self.document.replace_selection(text)
        } else {
            self.projection
                .get_or_init(|| Projection::new(&self.document))
                .replace(&mut self.document, selection, text)
                .map_err(|e| match e {
                    crate::mv_core::projection::ProjectionError::Edit(e) => e,
                    crate::mv_core::projection::ProjectionError::Stale => EditError::InvalidRange,
                })
        };
        self.reproject();
        result
    }
    pub fn insert(&mut self, text: &str) -> Result<bool, EditError> {
        self.replace(self.selection(), text)
    }

    pub(crate) fn pair_typed(&mut self, text: &str) -> bool {
        if !self.source_mode || self.staged.is_some() {
            return false;
        }
        let sel = self.document.selection();
        let range = sel.range();
        let src = self.document.source();
        let action = pair_action(text, !range.is_empty(), || {
            (
                src[..sel.head].chars().next_back(),
                src[sel.head..].chars().next(),
            )
        });
        match action {
            Some(PairAction::Skip) => self.select(Selection::caret(sel.head + 1)).is_ok(),
            Some(PairAction::Wrap(close)) => {
                let wrapped = format!("{text}{}{close}", &src[range.clone()]);
                let after = Selection {
                    anchor: sel.anchor + 1,
                    head: sel.head + 1,
                };
                let changed = self.document.replace_and_select(range, &wrapped, after);
                self.reproject();
                changed.is_ok()
            }
            None => false,
        }
    }
    pub fn set_source_mode(&mut self, source: bool) {
        self.cancel_composition();
        self.source_mode = source;
    }
    pub fn cancel_composition(&mut self) -> bool {
        self.staged.take().is_some() | self.document.cancel_composition()
    }
    pub fn commit_composition(&mut self, text: Option<&str>) -> Result<bool, EditError> {
        let Some(stage) = self.staged.take() else {
            return Ok(false);
        };
        let text = text.unwrap_or(&stage.text);
        if self.source_mode {
            // The document still owns the original, possibly reversed selection.
            // Reselecting the normalized IME range would flip the caret on undo.
            let changed = self.document.commit_composition(text);
            self.reproject();
            return changed;
        }
        self.document.cancel_composition();
        self.replace(stage.original, text)
    }
    /// Native ranges refer to the current displayed text, including preedit.
    /// Replacements inside preedit remain staged; expansion also stages the
    /// surrounding committed bytes, leaving save/recovery snapshots untouched.
    pub fn mark(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
    ) -> Result<(), EditError> {
        let shown = self.display_text();
        let range = range.unwrap_or_else(|| {
            self.marked_range()
                .unwrap_or_else(|| self.selection().range())
        });
        crate::mv_core::document::validate_range(&shown, &range)?;
        let mut original = Selection {
            anchor: range.start,
            head: range.end,
        };
        let mut staged_text = text.to_owned();
        let mut inserted_at = 0;
        if let Some(marked) = self.marked_range() {
            let start = range.start.min(marked.start);
            let end = range.end.max(marked.end);
            original = Selection {
                anchor: self.committed_display_offset(start, false),
                head: self.committed_display_offset(end, true),
            };
            staged_text = shown[start..end].to_owned();
            staged_text.replace_range(range.start - start..range.end - start, text);
            inserted_at = range.start - start;
        }
        let local = selection.unwrap_or(text.len()..text.len());
        crate::mv_core::document::validate_range(text, &local)?;
        let selection = Selection {
            anchor: inserted_at + local.start,
            head: inserted_at + local.end,
        };
        let source = if self.source_mode {
            original
        } else {
            self.projection().source_selection(original)?
        };
        self.document.cancel_composition();
        self.document.begin_composition(source.range())?;
        self.document.update_composition(&staged_text, selection)?;
        self.staged = Some(Stage {
            original,
            text: staged_text,
            selection,
        });
        Ok(())
    }
    pub fn replace_native(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
    ) -> Result<bool, EditError> {
        if self.staged.is_some() {
            self.mark(range, text, None)?;
            self.commit_composition(None)
        } else if let Some(range) = range {
            if self.source_mode {
                // Native replacement ranges are normalized. Reselecting one
                // first would lose the original caret direction on undo.
                let result = self.document.replace(range, text);
                self.reproject();
                return result;
            }
            self.replace(
                Selection {
                    anchor: range.start,
                    head: range.end,
                },
                text,
            )
        } else {
            self.insert(text)
        }
    }
    pub fn undo(&mut self) {
        if !self.cancel_composition() {
            self.document.undo();
        }
        self.reproject();
    }
    pub fn redo(&mut self) {
        if !self.cancel_composition() {
            self.document.redo();
        }
        self.reproject();
    }
    pub fn reproject(&mut self) {
        // Most edits never request a source-to-visual projection. Invalidate
        // it now and parse only when a command actually needs these ranges.
        self.projection.take();
    }
    pub fn horizontal(&mut self, forward: bool, extend: bool) {
        self.cancel_composition();
        let selection = self.selection();
        let text = self.committed_text();
        let next = if !extend && !selection.range().is_empty() {
            if forward {
                selection.range().end
            } else {
                selection.range().start
            }
        } else {
            adjacent_grapheme(text, selection.head, forward)
        };
        let _ = self.select(Selection {
            anchor: if extend { selection.anchor } else { next },
            head: next,
        });
    }
    /// Word classes for selection and word-wise moves: CJK characters group
    /// with their own run, so 双击选中整段中文而不是单个字。
    pub fn word_move(&mut self, forward: bool, extend: bool) {
        self.cancel_composition();
        let selection = self.selection();
        let next = word_edge(self.committed_text(), selection.head, forward);
        let _ = self.select(Selection {
            anchor: if extend { selection.anchor } else { next },
            head: next,
        });
    }
    pub fn delete_word(&mut self, forward: bool) {
        if self.cancel_composition() {
            return;
        }
        if self.selection().range().is_empty() {
            let edge = word_edge(self.committed_text(), self.selection().head, forward);
            let anchor = self.selection().anchor;
            let _ = self.select(Selection {
                anchor: if forward { anchor } else { edge },
                head: if forward { edge } else { anchor },
            });
        }
        let _ = self.insert("");
    }
    pub fn delete(&mut self, forward: bool) {
        if self.cancel_composition() {
            return;
        }
        if !forward && !self.source_mode && self.selection().range().is_empty() {
            let caret = self.selection().head;
            let source = self.document.source();
            if let Some(line) = self
                .projection()
                .lines()
                .iter()
                .find(|line| {
                    let structured = line.heading > 0
                        || matches!(
                            line.block,
                            crate::mv_core::markdown::Block::List { .. }
                                | crate::mv_core::markdown::Block::Quote { .. }
                        );
                    structured
                        && line.visible.start == caret
                        && line.content.start > line.source_start
                })
                .cloned()
            {
                // Backspace at the start of a structured block peels one level
                // of hidden structure instead of trapping the caret: a nested
                // item outdents, a nested quote drops one marker, and a
                // top-level block becomes an ordinary paragraph.
                let prefix = &source[line.source_start..line.content.start];
                let remove = match &line.block {
                    crate::mv_core::markdown::Block::List { .. }
                        if prefix.starts_with([' ', '\t']) =>
                    {
                        if prefix.starts_with('\t') {
                            1
                        } else {
                            prefix.chars().take_while(|ch| *ch == ' ').count().min(2)
                        }
                    }
                    crate::mv_core::markdown::Block::Quote { .. }
                        if prefix.matches('>').count() > 1 =>
                    {
                        let after = prefix.find('>').unwrap() + 1;
                        after + usize::from(prefix[after..].starts_with(' '))
                    }
                    _ => prefix.len(),
                };
                let caret = line.source_start + prefix.len() - remove;
                let _ = self.document.replace_and_select(
                    line.source_start..line.source_start + remove,
                    "",
                    Selection::caret(caret),
                );
                self.reproject();
                return;
            }
        }
        // At the start of a code body, Backspace takes the generic path: it
        // consumes the newline above and the fence becomes literal text, as
        // in Typora. No special-casing is needed.
        if self.selection().range().is_empty() {
            self.horizontal(forward, true);
        }
        let _ = self.insert("");
    }
    pub fn format_inline(&mut self, marker: &str) {
        self.cancel_composition();
        let range = self.document.selection().range();
        let selected = &self.document.source()[range.clone()];
        if selected.len() >= 2 * marker.len()
            && selected.starts_with(marker)
            && selected.ends_with(marker)
        {
            let body = selected[marker.len()..selected.len() - marker.len()].to_owned();
            let selection = Selection {
                anchor: range.start,
                head: range.start + body.len(),
            };
            let _ = self.document.replace_and_select(range, &body, selection);
            self.reproject();
            return;
        }
        let source = self.document.source();
        if !range.is_empty()
            && range.start >= marker.len()
            && source[..range.start].ends_with(marker)
            && source[range.end..].starts_with(marker)
        {
            let body = selected.to_owned();
            let start = range.start - marker.len();
            let end = range.end + marker.len();
            let _ = self.document.replace_and_select(
                start..end,
                &body,
                Selection {
                    anchor: start,
                    head: start + body.len(),
                },
            );
            self.reproject();
            return;
        }
        let replacement = format!("{marker}{selected}{marker}");
        let selection = Selection {
            anchor: range.start + marker.len(),
            head: range.end + marker.len(),
        };
        let _ = self
            .document
            .replace_and_select(range, &replacement, selection);
        self.reproject();
    }
    pub fn block(&mut self, prefix: &str, suffix: &str) {
        self.cancel_composition();
        let source = self.document.source();
        let head = self.document.selection().head;
        let start = source[..head].rfind('\n').map_or(0, |at| at + 1);
        let end = source[head..]
            .find('\n')
            .map_or(source.len(), |at| head + at);
        let body = self
            .projection()
            .lines()
            .iter()
            .find(|l| {
                l.source_start == start
                    && !matches!(l.block, crate::mv_core::markdown::Block::Code { .. })
            })
            .map_or(&source[start..end], |l| &source[l.content.clone()]);
        // Slash commands are consumed by the visual menu. A source line may
        // start with a path or a comment and must survive block formatting.
        let body = body.trim_end_matches('\r');
        let ending = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let prefix = prefix.replace('\n', ending);
        let suffix = suffix.replace('\n', ending);
        let cr = if end < source.len() && source[start..end].ends_with('\r') {
            "\r"
        } else {
            ""
        };
        let replacement = format!("{prefix}{body}{suffix}{cr}");
        let _ = self.document.replace_and_select(
            start..end,
            &replacement,
            Selection::caret(start + prefix.len() + body.len()),
        );
        self.reproject();
    }

    /// The table containing source offset `at`, as an index into
    /// `syntax.tables`. Table operations are ordinary source transactions.
    pub fn table_at(&self, at: usize) -> Option<usize> {
        self.projection()
            .syntax
            .tables
            .iter()
            .position(|t| t.full.start <= at && at <= t.full.end)
    }
    /// The body row (`None` on the header or delimiter line) and column of
    /// the table cell holding source offset `at`.
    pub fn table_cell_at(&self, index: usize, at: usize) -> Option<(Option<usize>, usize)> {
        let table = self.projection().syntax.tables.get(index)?;
        let source = self.document.source();
        let column = |line: &Range<usize>| {
            let raw = &source[line.start..at.clamp(line.start, line.end)];
            let leading = raw.trim_start_matches([' ', '\t']).starts_with('|');
            let mut pipes: usize = 0;
            let mut escape = false;
            for ch in raw.chars() {
                if escape {
                    escape = false;
                } else if ch == '\\' {
                    escape = true;
                } else if ch == '|' {
                    pipes += 1;
                }
            }
            pipes.saturating_sub(usize::from(leading))
        };
        if table.head.start <= at && at < table.head.end {
            return Some((None, column(&table.head)));
        }
        if table.delimiter.start <= at && at < table.delimiter.end {
            return Some((None, column(&table.delimiter)));
        }
        // At a shared row boundary, column zero belongs to the following row.
        for (row, range) in table.rows.iter().enumerate().rev() {
            if range.start <= at && at <= range.end {
                return Some((Some(row), column(range)));
            }
        }
        None
    }
    /// Insert an empty body row after `after` (`None`: as the first body row).
    pub fn table_insert_row(
        &mut self,
        index: usize,
        after: Option<usize>,
    ) -> Result<bool, EditError> {
        self.cancel_composition();
        let Some(table) = self.projection().syntax.tables.get(index) else {
            return Ok(false);
        };
        let source = self.document.source();
        let (reference, at) = match after {
            Some(row) => {
                let Some(r) = table.rows.get(row) else {
                    return Ok(false);
                };
                (r.clone(), r.end)
            }
            None => (
                table.rows.first().unwrap_or(&table.head).clone(),
                table.delimiter.end,
            ),
        };
        let raw = &source[reference];
        let (body, ending) = split_ending(raw);
        let (leading, cells, trailing) = split_row(body);
        let empty: Vec<String> = cells.iter().map(|_| " ".to_owned()).collect();
        let eol = if !ending.is_empty() {
            ending
        } else if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let needs_leading_eol = at > 0 && !source[..at].ends_with('\n');
        let line = if needs_leading_eol {
            format!("{eol}{}", join_row(&leading, &empty, &trailing))
        } else {
            format!("{}{eol}", join_row(&leading, &empty, &trailing))
        };
        let result = self.document.replace(at..at, &line);
        self.reproject();
        result
    }
    pub fn table_delete_row(&mut self, index: usize, row: usize) -> Result<bool, EditError> {
        self.cancel_composition();
        let Some(table) = self.projection().syntax.tables.get(index) else {
            return Ok(false);
        };
        let Some(range) = table.rows.get(row).cloned() else {
            return Ok(false);
        };
        let result = self.document.replace(range, "");
        self.reproject();
        result
    }
    /// Insert a column so it becomes index `at` (`at == columns` appends).
    pub fn table_insert_column(&mut self, index: usize, at: usize) -> Result<bool, EditError> {
        self.cancel_composition();
        let Some(table) = self.projection().syntax.tables.get(index).cloned() else {
            return Ok(false);
        };
        let source = self.document.source().to_owned();
        let mut lines = vec![(table.head.clone(), " ".to_owned())];
        lines.push((table.delimiter.clone(), " --- ".to_owned()));
        lines.extend(table.rows.iter().map(|r| (r.clone(), " ".to_owned())));
        let replacement = splice_columns(&source, &lines, |cells, cell| {
            cells.insert(at.min(cells.len()), cell);
        });
        let result = self.replace_table(&table.full, &replacement);
        self.reproject();
        result
    }
    pub fn table_delete_column(&mut self, index: usize, column: usize) -> Result<bool, EditError> {
        self.cancel_composition();
        let Some(table) = self.projection().syntax.tables.get(index).cloned() else {
            return Ok(false);
        };
        if table.alignments.len() <= 1 {
            return Ok(false);
        }
        let source = self.document.source().to_owned();
        let lines: Vec<_> = [(table.head.clone(), ())]
            .into_iter()
            .chain([(table.delimiter.clone(), ())])
            .chain(table.rows.iter().map(|r| (r.clone(), ())))
            .collect();
        let replacement = splice_columns(&source, &lines, |cells, ()| {
            if cells.len() > column {
                cells.remove(column);
            }
        });
        let result = self.replace_table(&table.full, &replacement);
        self.reproject();
        result
    }
    /// Reorder the raw body rows, keeping line endings at their original positions.
    pub fn table_sort(
        &mut self,
        index: usize,
        column: usize,
        descending: bool,
    ) -> Result<bool, EditError> {
        self.cancel_composition();
        let Some(table) = self.projection().syntax.tables.get(index) else {
            return Ok(false);
        };
        if table.rows.len() < 2 || column >= table.alignments.len() {
            return Ok(false);
        }
        let source = self.document.source();
        let Some(keys) = table_sort::column_text(source, table, column) else {
            return Ok(false);
        };
        let order = table_order(keys.into_iter(), descending);
        if order.iter().copied().eq(0..order.len()) {
            return Ok(false);
        }
        let range = table.rows[0].start..table.rows[order.len() - 1].end;
        let mut text = String::with_capacity(range.len());
        for (target, &original) in order.iter().enumerate() {
            if target > 0 {
                // Block quotes and lists can leave prefixes outside both
                // neighboring row ranges. Keep them in the target position.
                let gap = table.rows[target - 1].end..table.rows[target].start;
                text.push_str(source.get(gap).ok_or(EditError::InvalidRange)?);
            }
            text.push_str(split_ending(&source[table.rows[original].clone()]).0);
            text.push_str(split_ending(&source[table.rows[target].clone()]).1);
        }
        let row = self
            .table_cell_at(index, self.document.selection().head)
            .and_then(|(r, _)| r);
        let result = self.replace_table(&range, &text);
        self.reproject();
        if let Some(row) = row {
            self.table_select_cell(index, order.iter().position(|&r| r == row), column);
        }
        result
    }

    pub fn table_align(
        &mut self,
        index: usize,
        column: usize,
        align: crate::mv_core::markdown::Align,
    ) -> Result<bool, EditError> {
        self.cancel_composition();
        let Some(table) = self.projection().syntax.tables.get(index).cloned() else {
            return Ok(false);
        };
        if column >= table.alignments.len() {
            return Ok(false);
        }
        let source = self.document.source().to_owned();
        let raw = &source[table.delimiter.clone()];
        let (body, ending) = split_ending(raw);
        let (leading, mut cells, trailing) = split_row(body);
        while cells.len() < table.alignments.len() {
            cells.push(" --- ".to_owned());
        }
        let dashes = cells[column].matches('-').count().max(3);
        let rule = match align {
            crate::mv_core::markdown::Align::Left => format!(":{}", "-".repeat(dashes)),
            crate::mv_core::markdown::Align::Right => format!("{}:", "-".repeat(dashes)),
            crate::mv_core::markdown::Align::Center => format!(":{}:", "-".repeat(dashes)),
            crate::mv_core::markdown::Align::None => "-".repeat(dashes),
        };
        cells[column] = format!(" {rule} ");
        let line = format!("{}{ending}", join_row(&leading, &cells, &trailing));
        let result = self.replace_table(&table.delimiter, &line);
        self.reproject();
        result
    }
    /// Replace a table part, keeping a caret inside it on a boundary.
    fn replace_table(&mut self, range: &Range<usize>, text: &str) -> Result<bool, EditError> {
        let selection = self.document.selection();
        let map = |at: usize| {
            if at <= range.start {
                at
            } else if at >= range.end {
                at + text.len() - range.len()
            } else {
                let mut at = range.start + (at - range.start).min(text.len());
                while at > range.start && !text.is_char_boundary(at - range.start) {
                    at -= 1;
                }
                at
            }
        };
        self.document.replace_and_select(
            range.clone(),
            text,
            Selection {
                anchor: map(selection.anchor),
                head: map(selection.head),
            },
        )
    }

    /// Move selection to a specific cell of `table` (`row == None` is the header).
    pub fn table_select_cell(&mut self, table: usize, row: Option<usize>, column: usize) -> bool {
        let Some(t) = self.projection().syntax.tables.get(table).cloned() else {
            return false;
        };
        let line_range = match row {
            None => t.head,
            Some(i) => match t.rows.get(i) {
                Some(r) => r.clone(),
                None => return false,
            },
        };
        let line = &self.document.source()[line_range.clone()];
        let cells = crate::mv_core::markdown::table_cells(line);
        let Some((cell_range, _)) = cells.get(column).or_else(|| cells.last()) else {
            return false;
        };
        let abs = line_range.start + cell_range.start..line_range.start + cell_range.end;
        let _ = self.document.select(Selection {
            anchor: abs.start,
            head: abs.end,
        });
        true
    }
    /// Typora-style `Tab` / `Shift+Tab` cell navigation inside a pipe table.
    /// Pressing `Tab` on the very last cell inserts a new row below and focuses
    /// its first cell.
    pub fn table_tab(&mut self, reverse: bool) -> bool {
        let head = self.document.selection().head;
        let Some(table) = self.table_at(head) else {
            return false;
        };
        let Some(t) = self.projection().syntax.tables.get(table).cloned() else {
            return false;
        };
        let cols = t.alignments.len().max(1);
        let (row, col) = self.table_cell_at(table, head).unwrap_or((None, 0));
        if reverse {
            if col > 0 {
                return self.table_select_cell(table, row, col - 1);
            }
            match row {
                None => return false,
                Some(0) => return self.table_select_cell(table, None, cols - 1),
                Some(r) => return self.table_select_cell(table, Some(r - 1), cols - 1),
            }
        }
        if col + 1 < cols {
            return self.table_select_cell(table, row, col + 1);
        }
        match row {
            None => {
                if t.rows.is_empty() {
                    let _ = self.table_insert_row(table, None);
                    self.table_select_cell(table, Some(0), 0)
                } else {
                    self.table_select_cell(table, Some(0), 0)
                }
            }
            Some(r) if r + 1 < t.rows.len() => self.table_select_cell(table, Some(r + 1), 0),
            Some(r) => {
                let _ = self.table_insert_row(table, Some(r));
                self.table_select_cell(table, Some(r + 1), 0)
            }
        }
    }
    pub fn enter(&mut self) -> Result<bool, EditError> {
        self.cancel_composition();
        let source = self.document.source();
        let eol = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        if !self.selection().range().is_empty() {
            return self.insert(eol);
        }
        let head = self.document.selection().head;
        // Enter inside a table never splits a row: it appends a row below and
        // lands the caret in its first cell.
        if !self.source_mode
            && let Some(index) = self.table_at(head)
            && let Some((row, _)) = self.table_cell_at(index, head)
        {
            self.table_insert_row(index, row)?;
            let created = row.map_or(0, |row| row + 1);
            if let Some(row_range) = self
                .projection()
                .syntax
                .tables
                .get(index)
                .and_then(|table| table.rows.get(created))
            {
                let start = row_range.start;
                let raw = &self.document.source()[start..];
                // Land after the leading pipe and its padding space.
                let caret = raw
                    .find('|')
                    .map(|i| start + i + 1 + usize::from(raw[i + 1..].starts_with(' ')))
                    .unwrap_or(start);
                let _ = self.document.select(Selection::caret(caret));
                self.reproject();
            }
            return Ok(true);
        }
        let line = self
            .projection()
            .lines()
            .iter()
            .find(|l| l.source_start <= head && head <= l.source_end)
            .cloned();
        if !self.source_mode
            && let Some(line) = line
            && line.heading > 0
        {
            let tail = &source[head.min(line.content.end)..line.content.end];
            let closing = &source[line.content.end..line.source_end];
            let replacement = format!("{closing}{eol}{tail}");
            let caret = head + closing.len() + eol.len();
            let result = self.document.replace_and_select(
                head..line.source_end,
                &replacement,
                Selection::caret(caret),
            );
            self.reproject();
            return result;
        }
        let start = source[..head].rfind('\n').map_or(0, |i| i + 1);
        let end = source[head..].find('\n').map_or(source.len(), |i| head + i);
        let raw = &source[start..end].trim_end_matches('\r');
        if self
            .projection()
            .syntax
            .codes
            .iter()
            .any(|code| code.body.start <= head && head <= code.body.end)
        {
            let indent = &raw[..raw.len() - raw.trim_start_matches([' ', '\t']).len()];
            return self.insert(&format!("{eol}{indent}"));
        }
        let options = pulldown_cmark::Options::ENABLE_TASKLISTS
            | pulldown_cmark::Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
        let mut literal = false;
        let mut structured = false;
        for (event, range) in pulldown_cmark::Parser::new_ext(source, options).into_offset_iter() {
            if range.start <= head && head <= range.end {
                match event {
                    pulldown_cmark::Event::Start(
                        pulldown_cmark::Tag::CodeBlock(_) | pulldown_cmark::Tag::MetadataBlock(_),
                    ) => literal = true,
                    pulldown_cmark::Event::Start(
                        pulldown_cmark::Tag::Item | pulldown_cmark::Tag::BlockQuote(_),
                    ) => structured = true,
                    _ => {}
                }
            }
        }
        if structured
            && !literal
            && let Some((prefix, body)) = continuation(raw)
        {
            if body.trim().is_empty() {
                let indent = raw.len() - raw.trim_start_matches([' ', '\t']).len();
                let replacement = if indent >= 2 {
                    raw[2..].to_owned()
                } else if let Some(quote) = raw.strip_prefix("> ") {
                    quote.to_owned()
                } else {
                    String::new()
                };
                let result = self
                    .document
                    .replace(start..start + raw.len(), &replacement);
                self.reproject();
                return result;
            }
            return self.insert(&format!("{eol}{prefix}"));
        }
        self.insert(eol)
    }
}

fn continuation(line: &str) -> Option<(String, &str)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - trimmed.len()];
    let (marker, body) = if trimmed.starts_with("> ") {
        let mut body = trimmed;
        let mut marker = String::new();
        while let Some(rest) = body.strip_prefix("> ") {
            marker.push_str("> ");
            body = rest;
        }
        (marker, body)
    } else if ["- ", "* ", "+ "].iter().any(|p| trimmed.starts_with(p)) {
        (trimmed[..2].to_owned(), &trimmed[2..])
    } else {
        let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        let number = trimmed.get(..digits)?.parse::<u64>().ok()?;
        let rest = trimmed.get(digits..)?;
        if !rest.starts_with(". ") && !rest.starts_with(") ") {
            return None;
        }
        (
            format!("{}{} ", number.checked_add(1)?, &rest[..1]),
            &rest[2..],
        )
    };
    let (task, body) =
        if body.starts_with("[ ] ") || body.starts_with("[x] ") || body.starts_with("[X] ") {
            ("[ ] ", &body[4..])
        } else {
            ("", body)
        };
    Some((format!("{indent}{marker}{task}"), body))
}

/// Start at the caret, keeping the whole string available for contextual
/// boundaries (e.g. flag pairs) without walking the document from byte zero.
fn adjacent_grapheme(text: &str, at: usize, forward: bool) -> usize {
    let mut cursor = GraphemeCursor::new(at, text.len(), true);
    let next = if forward {
        cursor.next_boundary(text, 0)
    } else {
        cursor.prev_boundary(text, 0)
    };
    next.expect("the complete text is available").unwrap_or(at)
}

/// A native selection or hit-test can refer to a scalar inside a cluster.
fn grapheme_boundary(text: &str, at: usize, round_up: bool) -> usize {
    let at = text.floor_char_boundary(at);
    let mut cursor = GraphemeCursor::new(at, text.len(), true);
    if cursor
        .is_boundary(text, 0)
        .expect("the complete text is available")
    {
        at
    } else {
        adjacent_grapheme(text, at, round_up)
    }
}

/// Word classes for selection and word-wise moves:
/// - `0`: whitespace (including fullwidth `\u{3000}`)
/// - `1`: CJK ideographs, Hiragana, Katakana, Hangul (excluding CJK punctuation)
/// - `2`: Latin/alphanumeric letters, digits, and `_` identifiers
/// - `3`: ASCII and CJK/fullwidth punctuation & symbols (`，。、；：！？（）【】《》“”` etc.)
pub fn char_class(ch: char) -> u8 {
    if ch.is_whitespace() {
        0
    } else if matches!(
        ch,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2CEAF}'
            | '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
            | '\u{AC00}'..='\u{D7AF}'
    ) {
        1
    } else if ch.is_alphanumeric() || ch == '_' {
        2
    } else {
        3
    }
}

/// Byte range of the word or symbol run at `byte_idx` for double-click selection.
///
/// Punctuation (`char_class == 3`) groups only identical consecutive symbols (so
/// `...` or `——` select together while `），` or `”。` select only the clicked mark).
pub fn word_range_at(text: &str, byte_idx: usize) -> Option<Range<usize>> {
    if text.is_empty() {
        return None;
    }
    let at = if byte_idx >= text.len() {
        adjacent_grapheme(text, text.len(), false)
    } else {
        grapheme_boundary(text, byte_idx, false)
    };
    let clicked = text[at..].graphemes(true).next()?;
    let cls = grapheme_class(clicked);
    let matches_run = |other: &str| -> bool {
        if cls == 3 {
            other == clicked
        } else {
            grapheme_class(other) == cls
        }
    };
    let mut start = at;
    for cluster in text[..at].graphemes(true).rev() {
        if !matches_run(cluster) {
            break;
        }
        start -= cluster.len();
    }
    let mut end = at + clicked.len();
    for cluster in text[end..].graphemes(true) {
        if !matches_run(cluster) {
            break;
        }
        end += cluster.len();
    }
    Some(start..end)
}

fn grapheme_class(cluster: &str) -> u8 {
    char_class(cluster.chars().next().expect("nonempty grapheme"))
}

/// The caret position a word-wise move lands on: past the current run and
/// any whitespace ahead, or before the run and whitespace behind.
pub fn word_edge(text: &str, at: usize, forward: bool) -> usize {
    let mut end = grapheme_boundary(text, at, !forward);
    if forward {
        let mut run = None;
        for cluster in text[end..].graphemes(true) {
            let class = grapheme_class(cluster);
            if class != 0 && run.is_some_and(|prev| prev != class) {
                break;
            }
            run = Some(class);
            end += cluster.len();
        }
    } else {
        let mut run = 0;
        for cluster in text[..end].graphemes(true).rev() {
            let class = grapheme_class(cluster);
            if run != 0 && run != class {
                break;
            }
            run = class;
            end -= cluster.len();
        }
    }
    end
}

#[test]
fn sort_preserves_raw_source_header_and_final_newline() {
    let s = "| a | b |\r\n| :--- | ---: |\r\n| p\\|q | 12 |\r\n| *x* | 2 |\r\n| y | 2 |";
    let mut editor = Editor::new(s);
    assert!(editor.table_sort(0, 1, false).unwrap());
    assert_eq!(
        editor.document.source(),
        "| a | b |\r\n| :--- | ---: |\r\n| *x* | 2 |\r\n| y | 2 |\r\n| p\\|q | 12 |"
    );
    editor.undo();
    assert_eq!(editor.document.source(), s);
    assert_eq!(
        table_order(["Z", "", "a", "A"].into_iter().map(str::to_owned), true),
        [0, 2, 3, 1]
    );
}

/// A table at the end of a file may have no trailing line ending.
fn split_ending(raw: &str) -> (&str, &str) {
    if let Some(body) = raw.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = raw.strip_suffix('\n') {
        (body, "\n")
    } else {
        (raw, "")
    }
}

/// Split a pipe-table row into its leading pipe, raw cells (padding kept) and
/// trailing pipe, so column operations rebuild it without changing the
/// spelling of untouched cells. Escaped pipes stay inside their cell.
fn split_row(line: &str) -> (String, Vec<String>, String) {
    let (leading, rest) = match line.find('|') {
        Some(i) if line[..i].trim().is_empty() => (&line[..=i], &line[i + 1..]),
        _ => ("", line),
    };
    let trimmed = rest.trim_end();
    let (rest, trailing) = if trimmed.ends_with('|') && !trimmed.ends_with("\\|") {
        (&rest[..trimmed.len() - 1], "|")
    } else {
        (rest, "")
    };
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut escape = false;
    for ch in rest.chars() {
        if escape {
            cell.push(ch);
            escape = false;
        } else if ch == '\\' {
            cell.push(ch);
            escape = true;
        } else if ch == '|' {
            cells.push(std::mem::take(&mut cell));
        } else {
            cell.push(ch);
        }
    }
    cells.push(cell);
    (leading.to_string(), cells, trailing.to_string())
}

fn join_row(leading: &str, cells: &[String], trailing: &str) -> String {
    format!("{leading}{}{trailing}", cells.join("|"))
}

/// Rebuild a table line by line, running `splice` on each line's cells.
fn splice_columns<T: Clone>(
    source: &str,
    lines: &[(Range<usize>, T)],
    mut splice: impl FnMut(&mut Vec<String>, T),
) -> String {
    let mut replacement = String::new();
    for (range, value) in lines {
        let (body, ending) = split_ending(&source[range.clone()]);
        let (leading, mut cells, trailing) = split_row(body);
        splice(&mut cells, value.clone());
        replacement.push_str(&join_row(&leading, &cells, &trailing));
        replacement.push_str(ending);
    }
    replacement
}

#[cfg(test)]
mod word_selection_tests {
    use super::*;

    #[test]
    fn preedit_offsets_never_index_source_or_trigger_line_copy_and_cut() {
        for source in ["", "中", "😀尾", "甲\r\n👩🏽‍💻"] {
            let mut editor = Editor::new(source);
            editor.set_source_mode(true);
            for preedit in ["he", "汉", "拼音候选👩🏽‍💻 比正文更长"] {
                editor.mark(None, preedit, None).unwrap();
                assert_eq!(editor.selection().head, preedit.len());
                assert_eq!(editor.selected_source_text(), None);
                assert_eq!(editor.source_clipboard(), None);
                assert_eq!(editor.document.source(), source);
                assert_eq!(editor.document.selection(), Selection::caret(0));
                assert!(editor.cancel_composition());
                assert_eq!(editor.selected_source_text(), Some(""));
                assert_eq!(editor.selection(), Selection::caret(0));
                assert!(!editor.document.can_undo());
            }
        }
    }

    #[test]
    fn cancelling_and_committing_over_a_reversed_selection_preserve_source_boundaries() {
        let mut editor = Editor::new("前😀字后\r\n下一行");
        editor.set_source_mode(true);
        let selected = Selection {
            anchor: 10,
            head: 3,
        };
        editor.select(selected).unwrap();
        editor.mark(None, "zhongwen", Some(0..5)).unwrap();
        assert_eq!(editor.selected_source_text(), None);
        assert_eq!(editor.source_clipboard(), None);
        editor.cancel_composition();
        assert_eq!(editor.selection(), selected);
        assert_eq!(editor.selected_source_text(), Some("😀字"));
        assert_eq!(editor.source_clipboard(), Some(("😀字", 3..10)));
        editor.mark(None, "zhong", None).unwrap();
        editor.mark(None, "中文", Some(0..6)).unwrap();
        assert!(editor.commit_composition(Some("中🌊")).unwrap());
        assert_eq!(editor.selection(), Selection::caret(10));
        assert_eq!(editor.selected_source_text(), Some(""));
        assert_eq!(editor.source_clipboard(), Some(("前中🌊后", 0..15)));
        editor.select(selected).unwrap();
        let (copied, cut) = editor.source_clipboard().unwrap();
        assert_eq!(copied, "中🌊");
        editor.document.replace(cut, "").unwrap();
        assert_eq!(editor.document.source(), "前后\r\n下一行");
        editor.undo();
        assert_eq!(editor.selected_source_text(), Some("中🌊"));
        editor.undo();
        assert_eq!(editor.document.source(), "前😀字后\r\n下一行");
        assert_eq!(editor.selection(), selected);
        editor.redo();
        assert_eq!(editor.selection(), Selection::caret(10));
    }

    #[test]
    fn empty_preedit_preserves_the_entire_original_replacement_range() {
        for explicit in [false, true] {
            let mut editor = Editor::new("前😀字后");
            editor.set_source_mode(true);
            let selected = Selection {
                anchor: 10,
                head: 3,
            };
            editor.select(selected).unwrap();
            editor.mark(None, "zhong", None).unwrap();
            editor.mark(None, "", None).unwrap();
            assert_eq!(editor.display_text(), "前后");
            assert_eq!(editor.committed_display_offset(3, false), 3);
            assert_eq!(editor.committed_display_offset(3, true), 10);
            assert_eq!(editor.committed_display_offset(6, true), 13);
            assert!(
                editor
                    .replace_native(explicit.then_some(3..3), "中")
                    .unwrap()
            );
            assert_eq!(editor.document.source(), "前中后");
            editor.undo();
            assert_eq!(editor.document.source(), "前😀字后");
            assert_eq!(editor.selection(), selected);
            editor.redo();
            assert_eq!(editor.document.source(), "前中后");
        }
    }

    #[test]
    fn native_replacement_undo_keeps_the_caret_at_the_start_of_a_reversed_selection() {
        let mut editor = Editor::new("前😀字后");
        editor.set_source_mode(true);
        let selected = Selection {
            anchor: 10,
            head: 3,
        };
        editor.select(selected).unwrap();
        for (composing, range) in [(false, None), (false, Some(3..10)), (true, None)] {
            if composing {
                editor.mark(None, "zhongwen", None).unwrap();
                editor.mark(None, "中文很长的组字👩🏽‍💻", None).unwrap();
            }
            assert!(editor.replace_native(range, "中🌊").unwrap());
            assert_eq!(editor.document.source(), "前中🌊后");
            assert_eq!(editor.selection(), Selection::caret(10));
            editor.undo();
            assert_eq!(editor.document.source(), "前😀字后");
            assert_eq!(editor.selection(), selected);
        }
    }

    #[test]
    fn source_local_graphemes_match_full_unicode_segmentation() {
        let text = "中文e\u{301}\r\n👩🏽‍💻🇨🇳🇯🇵🇰क्‍ष!";
        let boundaries: Vec<_> = text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect();
        for at in text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
        {
            let before = boundaries
                .iter()
                .copied()
                .rev()
                .find(|&i| i < at)
                .unwrap_or(0);
            let after = boundaries
                .iter()
                .copied()
                .find(|&i| i > at)
                .unwrap_or(text.len());
            assert_eq!(adjacent_grapheme(text, at, false), before, "left at {at}");
            assert_eq!(adjacent_grapheme(text, at, true), after, "right at {at}");
        }
    }

    #[test]
    fn source_large_prefix_caret_deletion_and_words_preserve_clusters() {
        for size in [1 << 20, 4 << 20] {
            let word = "cafe\u{301}";
            let prefix = "x".repeat(size);
            let text = format!("{prefix}\r\n中文 👩🏽‍💻{word}");
            let mut editor = Editor::new(text.clone());
            editor.set_source_mode(true);
            editor.select(Selection::caret(text.len())).unwrap();
            editor.horizontal(false, false);
            assert_eq!(&text[editor.selection().head..], "e\u{301}");
            editor.horizontal(true, true);
            assert_eq!(&text[editor.selection().range()], "e\u{301}");
            editor.horizontal(true, false);
            editor.word_move(false, false);
            let word_start = text.len() - word.len();
            assert_eq!(editor.selection(), Selection::caret(word_start));
            assert_eq!(&text[word_range_at(&text, text.len() - 1).unwrap()], word);
            editor.delete(false);
            assert_eq!(&editor.committed_text()[size..], "\r\n中文 cafe\u{301}");
            editor.undo();
            editor.select(Selection::caret(word_start)).unwrap();
            editor.word_move(true, false);
            assert_eq!(editor.selection(), Selection::caret(text.len()));
            editor.delete_word(false);
            assert_eq!(&editor.committed_text()[size..], "\r\n中文 👩🏽‍💻");
            editor.select(Selection::caret(size + 2)).unwrap();
            editor.delete_word(true);
            assert_eq!(&editor.committed_text()[size..], "\r\n👩🏽‍💻");
            editor.delete(true);
            assert_eq!(&editor.committed_text()[size..], "\r\n");
            editor.delete(false);
            assert_eq!(editor.committed_text(), prefix);
            assert!(editor.projection.get().is_none());
        }
    }

    #[test]
    fn empty_unclosed_fence_allows_enter_and_switching_views() {
        for fence in ["~~~rust", "```", "```python", "~~~"] {
            for eol in ["\n", "\r\n"] {
                let mut editor = Editor::new(format!("{fence}{eol}"));
                editor.set_source_mode(true);
                editor
                    .select(Selection::caret(editor.document.source().len()))
                    .unwrap();
                for _ in 0..2 {
                    let code = &editor.projection().syntax.codes[0];
                    assert!(code.closing.is_empty());
                    assert_eq!(
                        code.body,
                        fence.len() + eol.len()..editor.document.source().len()
                    );
                    editor.enter().unwrap();
                }
                editor.set_source_mode(false);
                assert_eq!(editor.projection().text(), "\n\n");
                editor.set_source_mode(true);
                assert_eq!(
                    editor.document.source(),
                    format!("{fence}{}", eol.repeat(3))
                );
            }
        }
    }

    #[test]
    fn source_line_edges_and_deletions_preserve_whole_terminators() {
        for eol in ["\r\n", "\n"] {
            let src = format!("a{eol}b");
            let mut editor = Editor::new(&src);
            editor.set_source_mode(true);
            let first = source_line(&src, 0);
            let last = source_line(&src, src.len());
            assert_eq!(first.content, 0..1);
            assert_eq!(first.ending, eol);
            assert_eq!(last.ending, eol);
            assert_eq!(&src[first.deletion], format!("a{eol}"));
            assert_eq!(&src[last.deletion.clone()], format!("{eol}b"));
            editor
                .select(Selection::caret(src.find('\n').unwrap()))
                .unwrap();
            assert_eq!(editor.selection(), Selection::caret(first.content.end));
            editor.insert("1").unwrap();
            assert_eq!(editor.document.source(), format!("a1{eol}b"));
            editor.undo();
            editor
                .select(Selection {
                    anchor: 0,
                    head: first.content.end,
                })
                .unwrap();
            editor.insert("2").unwrap();
            assert_eq!(editor.document.source(), format!("2{eol}b"));
            editor.document.replace(last.deletion, "").unwrap();
            assert_eq!(editor.document.source(), "2");
        }
        assert_eq!(source_line("a\r", 0).content, 0..2);
        assert_eq!(source_line("a\r\n", 3).deletion, 1..3);
    }

    #[test]
    fn source_tab_width_preserves_selection_and_markdown_context() {
        for width in [2, 4] {
            let mut editor = Editor::new("甲\r\nb\r\nc");
            editor.set_source_mode(true);
            let original = Selection {
                anchor: "甲\r\nb\r\n".len(),
                head: 0,
            };
            editor.select(original).unwrap();
            editor.indent(false, width);
            let prefix = " ".repeat(width as usize);
            assert_eq!(
                editor.document.source(),
                format!("{prefix}甲\r\n{prefix}b\r\nc")
            );
            editor.indent(true, width);
            assert_eq!(editor.document.source(), "甲\r\nb\r\nc");
            assert_eq!(editor.selection(), original);
            let mut quote = Editor::new("> b");
            quote.set_source_mode(true);
            quote.select(Selection::caret(3)).unwrap();
            quote.indent(false, width);
            assert_eq!(quote.document.source(), "> > b");
            quote.indent(true, width);
            assert_eq!(quote.document.source(), "> b");
        }
        let table = "| a | b |\n| --- | --- |\n| c | d |";
        let mut editor = Editor::new(table);
        editor.set_source_mode(true);
        editor.select(Selection::caret(2)).unwrap();
        assert!(editor.table_tab(false));
        assert!(editor.table_tab(true));
        assert_eq!(editor.document.source(), table);
    }

    #[test]
    fn source_pairs_wrap_reversed_utf8_selection_and_skip_a_closer() {
        let mut editor = Editor::new("甲🙂");
        editor.set_source_mode(true);
        let original = Selection {
            anchor: "甲🙂".len(),
            head: 0,
        };
        editor.select(original).unwrap();
        assert!(editor.pair_typed("("));
        assert_eq!(editor.document.source(), "(甲🙂)");
        assert_eq!(
            editor.selection(),
            Selection {
                anchor: original.anchor + 1,
                head: 1
            }
        );
        editor
            .select(Selection::caret(1 + original.anchor))
            .unwrap();
        assert!(editor.pair_typed(")"));
        assert_eq!(
            editor.selection(),
            Selection::caret(editor.document.source().len())
        );
        editor.undo();
        assert_eq!(editor.document.source(), "甲🙂");
        assert_eq!(editor.selection(), original);
    }

    #[test]
    fn projection_is_lazy_and_invalidated_by_edits() {
        let mut editor = Editor::new("# Hello");
        assert!(editor.projection.get().is_none());
        assert_eq!(editor.projection().text(), "Hello");
        editor.set_source_mode(true);
        editor
            .replace(Selection { anchor: 2, head: 7 }, "world")
            .unwrap();
        assert!(editor.projection.get().is_none());
        assert!(matches!(editor.display_text(), Cow::Borrowed("# world")));
        editor.set_source_mode(false);
        assert_eq!(editor.projection().text(), "world");
        editor.undo();
        assert_eq!(editor.projection().text(), "Hello");
        editor.redo();
        assert_eq!(editor.projection().text(), "world");
    }

    #[test]
    fn source_heading_keeps_slash_prefixed_lines() {
        for text in ["/usr/local/bin", "// 行注释", "/标题\r\n正文"] {
            let mut editor = Editor::new(text);
            editor.set_source_mode(true);
            editor.block("# ", "");
            assert_eq!(editor.document.source(), format!("# {text}"));
            editor.undo();
            assert_eq!(editor.document.source(), text);
        }
    }

    #[test]
    fn cjk_punctuation_splits_clauses_cleanly() {
        let s = "DynamicClass对象，用于后续处理。";
        // Clicking after the fullwidth comma selects only the clause after it,
        // never crossing `，` or `。`.
        let after_comma = s.find("用于").unwrap();
        let range = word_range_at(s, after_comma).unwrap();
        assert_eq!(&s[range], "用于后续处理");

        // Clicking on `对象` stops at Latin `DynamicClass` and fullwidth `，`.
        let on_obj = s.find("对象").unwrap();
        assert_eq!(&s[word_range_at(s, on_obj).unwrap()], "对象");

        // Clicking on `DynamicClass` selects only the English identifier.
        assert_eq!(&s[word_range_at(s, 3).unwrap()], "DynamicClass");

        // Clicking on `，` selects only `，`.
        let on_comma = s.find('，').unwrap();
        assert_eq!(&s[word_range_at(s, on_comma).unwrap()], "，");

        // Clicking at end of line selects only `。`, never the whole sentence.
        assert_eq!(&s[word_range_at(s, s.len()).unwrap()], "。");
    }

    #[test]
    fn adjacent_punctuation_and_identifiers() {
        let s = "测试（my_var_name）。。。";
        let on_var = s.find("var").unwrap();
        assert_eq!(&s[word_range_at(s, on_var).unwrap()], "my_var_name");

        let on_paren = s.find('）').unwrap();
        assert_eq!(&s[word_range_at(s, on_paren).unwrap()], "）");

        let on_dots = s.find('。').unwrap();
        assert_eq!(&s[word_range_at(s, on_dots).unwrap()], "。。。");
    }

    #[test]
    fn enter_in_header_only_table_at_eof_without_trailing_newline_inserts_clean_row() {
        let mut editor = Editor::new("| a | b |\n| --- | --- |");
        editor.document.select(Selection::caret(2)).unwrap();
        assert!(editor.enter().unwrap());
        assert_eq!(editor.document.source(), "| a | b |\n| --- | --- |\n| | |");
        assert_eq!(editor.projection().syntax.tables.len(), 1);
        assert_eq!(editor.projection().syntax.tables[0].rows.len(), 1);

        // Out-of-bounds table indices fail safely without panicking.
        assert!(!editor.table_insert_row(99, None).unwrap());
        assert!(!editor.table_delete_row(99, 0).unwrap());
        assert!(!editor.table_insert_column(99, 0).unwrap());
        assert!(!editor.table_delete_column(99, 0).unwrap());
    }
}
