//! Selection management, caret navigation, slash triggers, and visual search/replace.

use super::ProseEngine;
use crate::preferences::LineEndingPref;
use crate::rich_editor::{
    model::{Node, utf16_len},
    state::{AllSelection, Selection, TextSelection, TransactionOrigin},
    tables::{CellSelection, cell_around},
};
use crate::search::ReplacementTooLarge;
use unicode_segmentation::UnicodeSegmentation;

/// Map successive non-overlapping byte matches without rescanning text.
fn visual_offsets(
    text: &str,
    start: usize,
) -> impl FnMut(regex::Match<'_>) -> std::ops::Range<usize> {
    let (mut byte, mut pos) = (0, start);
    move |m| {
        let from = pos + utf16_len(&text[byte..m.start()]);
        let to = from + utf16_len(m.as_str());
        byte = m.end();
        pos = to;
        from..to
    }
}

impl ProseEngine {
    /// Set a text selection between two ProseMirror document positions.
    /// Keeps character-level [`TextSelection`] even across table cells so
    /// dragging across cells highlights exact text rather than whole cell blocks.
    pub fn set_text_selection(&mut self, anchor: usize, head: usize) -> bool {
        let max = self.state.doc().content().size();
        let a = anchor.min(max);
        let h = head.min(max);
        let sel = TextSelection::create(self.state.doc(), a, Some(h));
        let mut tr = self.state.tr();
        tr.set_selection(sel);
        self.apply(tr)
    }

    /// Whether the current selection is a non-empty [`TextSelection`] spanning
    /// across two different cells of the same table.
    pub(super) fn is_cross_cell_text_selection(&self) -> bool {
        let sel = self.state.selection();
        if sel.empty() || sel.as_text().is_none() {
            return false;
        }
        let doc = self.state.doc();
        let (Ok(from), Ok(to)) = (doc.resolve(sel.from()), doc.resolve(sel.to())) else {
            return false;
        };
        let (Some(a), Some(b)) = (cell_around(&from), cell_around(&to)) else {
            return false;
        };
        a.pos != b.pos && self.table_pos_at(sel.from()) == self.table_pos_at(sel.to())
    }

    /// Exact selected text for a cross-cell [`TextSelection`] within one table:
    /// cells in the same row are separated by `\t`, rows by `\n`.
    pub(super) fn cross_cell_selected_text(&self) -> Option<String> {
        if !self.is_cross_cell_text_selection() {
            return None;
        }
        let sel = self.state.selection();
        let (from, to) = (sel.from(), sel.to());
        let doc = self.state.doc();
        let table_pos = self.table_pos_at(from)?;
        let table = doc.node_at(table_pos)?;
        let mut rows_out = Vec::new();
        let mut rpos = table_pos + 1;
        for r_idx in 0..table.child_count() {
            let row = table.child(r_idx);
            let r_sz = row.node_size();
            let mut cols_out = Vec::new();
            let mut cpos = rpos + 1;
            for c_idx in 0..row.child_count() {
                let cell = row.child(c_idx);
                let c_sz = cell.node_size();
                let c_start = cpos + 1;
                let c_end = cpos + c_sz - 1;
                let lo = from.max(c_start);
                let hi = to.min(c_end);
                if lo <= hi && from < c_end && to > c_start {
                    cols_out.push(doc.text_between(lo, hi, Some("\n"), None));
                }
                cpos += c_sz;
            }
            if !cols_out.is_empty() {
                rows_out.push(cols_out.join("\t"));
            }
            rpos += r_sz;
        }
        Some(rows_out.join("\n"))
    }

    /// Safely delete (and optionally replace) a cross-cell [`TextSelection`]
    /// inside a table without removing cell/row boundaries.
    pub(super) fn delete_cross_cell_text_selection(&mut self, insert: Option<&str>) -> bool {
        let sel = self.state.selection();
        let (from, to) = (sel.from(), sel.to());
        let doc = self.state.doc();
        let Some(table_pos) = self.table_pos_at(from) else {
            return false;
        };
        let Some(table) = doc.node_at(table_pos) else {
            return false;
        };
        // Collect overlapping character ranges inside each cell textblock.
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut rpos = table_pos + 1;
        for r_idx in 0..table.child_count() {
            let row = table.child(r_idx);
            let r_sz = row.node_size();
            let mut cpos = rpos + 1;
            for c_idx in 0..row.child_count() {
                let cell = row.child(c_idx);
                let c_sz = cell.node_size();
                let mut ipos = cpos + 1;
                for k in 0..cell.child_count() {
                    let sub = cell.child(k);
                    let s_sz = sub.node_size();
                    if sub.is_textblock() {
                        let s_start = ipos + 1;
                        let s_end = ipos + s_sz - 1;
                        let lo = from.max(s_start);
                        let hi = to.min(s_end);
                        if lo < hi {
                            ranges.push((lo, hi));
                        }
                    }
                    ipos += s_sz;
                }
                cpos += c_sz;
            }
            rpos += r_sz;
        }
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Input);
        for (lo, hi) in ranges.into_iter().rev() {
            if tr.delete(lo, hi).is_err() {
                return false;
            }
        }
        let mut caret = from.min(tr.doc().content().size());
        if let Some(text) = insert
            && !text.is_empty()
        {
            let before = tr.steps.len();
            tr.insert_text(text, Some(caret), Some(caret));
            if tr.steps.len() == before {
                return false;
            }
            caret += utf16_len(text);
        }
        tr.set_selection(TextSelection::create(tr.doc(), caret, None));
        self.apply(tr)
    }

    /// Document position of the true selection anchor. For a [`CellSelection`],
    /// returns a position inside the anchor cell rather than the head cell's
    /// start (since `CellSelection::anchor()` points into the head cell).
    pub fn selection_anchor_pos(&self) -> usize {
        let sel = self.state.selection();
        if let Some(cells) = sel.as_custom::<CellSelection>() {
            return cells.anchor_cell().pos + 1;
        }
        sel.anchor()
    }

    pub fn select_all(&mut self) -> bool {
        let mut tr = self.state.tr();
        tr.set_selection(AllSelection::new(self.state.doc()).into());
        self.apply(tr)
    }

    /// Progressive Select All (MarkText / Typora style):
    /// 1. First press selects the current non-empty textblock (heading, paragraph,
    ///    code block, table cell, etc.).
    /// 2. Second press (or when the current block is already fully selected or
    ///    empty) selects the entire document (`AllSelection`).
    pub fn select_all_progressive(&mut self) -> bool {
        let sel = self.state.selection();
        if let Ok(rpos) = self.state.doc().resolve(sel.head()) {
            let parent = rpos.parent();
            if parent.is_textblock() && parent.content().size() > 0 {
                let block_start = rpos.start(rpos.depth);
                let block_end = rpos.end(rpos.depth);
                if sel.from() != block_start || sel.to() != block_end {
                    return self.set_text_selection(block_start, block_end);
                }
            }
        }
        self.select_all()
    }
    /// Leave an exitable inline mark (`code`, `bold`, `italic`, `strike`, `highlight`, `link`)
    /// when pressing Right at the end of a textblock (Tiptap/NSH `Mark.handleExit`).
    fn try_exit_mark(&mut self) -> bool {
        let sel = self.state.selection();
        if !sel.empty() {
            return false;
        }
        let head = sel.head();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };
        if head != rpos.end(rpos.depth) || !rpos.parent().inline_content() {
            return false;
        }
        let active_marks = self
            .state
            .stored_marks()
            .map(<[_]>::to_vec)
            .unwrap_or_else(|| rpos.marks());
        if active_marks.is_empty() {
            return false;
        }
        let mut tr = self.state.tr();
        tr.set_stored_marks(Some(Vec::new()));
        self.apply(tr)
    }

    /// Move caret one Unicode grapheme left or right across textblocks.
    pub fn move_horizontal(&mut self, forward: bool, extend: bool) -> bool {
        self.cancel_preedit();
        if forward && !extend && self.try_exit_mark() {
            return true;
        }
        let doc = self.state.doc();
        let sel = self.state.selection();
        let max = doc.content().size();
        let prev_head = sel.head();
        if !extend && !sel.empty() {
            let edge = if forward { sel.to() } else { sel.from() };
            let moved = self.set_text_selection(edge, edge);
            self.commit_inline_markdown_at(prev_head, Some(edge));
            return moved;
        }
        let head = sel.head();
        let anchor = sel.anchor();
        let next = if forward {
            self.next_caret_pos(head, max)
        } else {
            self.prev_caret_pos(head)
        };
        if extend {
            self.set_text_selection(anchor, next)
        } else {
            let moved = self.set_text_selection(next, next);
            self.commit_inline_markdown_at(prev_head, Some(next));
            moved
        }
    }

    pub(super) fn next_caret_pos(&self, pos: usize, max: usize) -> usize {
        let doc = self.state.doc();
        if pos >= max {
            return max;
        }
        if let Ok(rpos) = doc.resolve(pos)
            && rpos.parent().is_textblock()
            && rpos.parent_offset < rpos.parent().content().size()
        {
            let parent = rpos.parent();
            let block_start = rpos.start(rpos.depth);
            let target_u16 = rpos.parent_offset;
            let mut pm_off = 0usize;
            for i in 0..parent.child_count() {
                let child = parent.child(i);
                let child_end = pm_off + child.node_size();
                if target_u16 < child_end {
                    if let Some(s) = child.text() {
                        let local_target = target_u16 - pm_off;
                        let mut u16_acc = 0usize;
                        for g in s.graphemes(true) {
                            let step = utf16_len(g);
                            if u16_acc + step > local_target {
                                return (block_start + pm_off + u16_acc + step).min(max);
                            }
                            u16_acc += step;
                        }
                    }
                    return (block_start + child_end).min(max);
                }
                pm_off = child_end;
            }
        }
        let mut probe = pos + 1;
        while probe <= max {
            if let Ok(rp) = doc.resolve(probe)
                && rp.parent().is_textblock()
            {
                return probe;
            }
            probe += 1;
        }
        pos
    }

    pub(super) fn prev_caret_pos(&self, pos: usize) -> usize {
        if pos == 0 {
            return 0;
        }
        let doc = self.state.doc();
        if let Ok(rpos) = doc.resolve(pos)
            && rpos.parent().is_textblock()
            && rpos.parent_offset > 0
        {
            let parent = rpos.parent();
            let block_start = rpos.start(rpos.depth);
            let target_u16 = rpos.parent_offset;
            let mut pm_off = 0usize;
            for i in 0..parent.child_count() {
                let child = parent.child(i);
                let child_end = pm_off + child.node_size();
                if target_u16 <= child_end {
                    if let Some(s) = child.text() {
                        let local_target = target_u16 - pm_off;
                        let mut u16_acc = 0usize;
                        let mut prev_u16 = 0usize;
                        for g in s.graphemes(true) {
                            let step = utf16_len(g);
                            prev_u16 = u16_acc;
                            if u16_acc + step >= local_target {
                                break;
                            }
                            u16_acc += step;
                        }
                        return block_start + pm_off + prev_u16;
                    }
                    return block_start + pm_off;
                }
                pm_off = child_end;
            }
            return block_start + pm_off;
        }
        let mut probe = pos.saturating_sub(1);
        while probe > 0 {
            if let Ok(rp) = doc.resolve(probe)
                && rp.parent().is_textblock()
            {
                return probe;
            }
            probe = probe.saturating_sub(1);
        }
        pos
    }

    /// Move to start or end of current textblock (Home / End).
    pub fn move_line_edge(&mut self, end: bool, extend: bool) -> bool {
        self.cancel_preedit();
        let sel = self.state.selection();
        let prev_head = sel.head();
        let Ok(rpos) = self.state.doc().resolve(prev_head) else {
            return false;
        };
        let target = if end {
            rpos.end(rpos.depth)
        } else {
            rpos.start(rpos.depth)
        };
        if extend {
            self.set_text_selection(sel.anchor(), target)
        } else {
            let moved = self.set_text_selection(target, target);
            self.commit_inline_markdown_at(prev_head, Some(target));
            moved
        }
    }
    /// True when typing `/` should open MarkType's slash block menu (empty ordinary paragraph).
    pub fn can_open_slash(&self) -> bool {
        let sel = self.state.selection();
        if !sel.empty() || self.preedit.is_some() {
            return false;
        }
        let Ok(rpos) = self.state.doc().resolve(sel.head()) else {
            return false;
        };
        rpos.depth == 1
            && rpos.parent().ty().name() == "paragraph"
            && rpos.parent().content().size() == 0
    }

    /// Extract active `/query` from the current paragraph up to the caret.
    pub fn current_slash_query(&self) -> Option<String> {
        let sel = self.state.selection();
        if !sel.empty() {
            return None;
        }
        let rpos = self.state.doc().resolve(sel.head()).ok()?;
        if rpos.parent().ty().name() != "paragraph" {
            return None;
        }
        let text = rpos.parent().text_content();
        let byte_head = pm_offset_to_text_byte(rpos.parent(), rpos.parent_offset);
        text[..byte_head]
            .strip_prefix('/')
            .filter(|q| q.len() < 48 && !q.contains(' '))
            .map(str::to_lowercase)
    }

    /// Delete the leading `/query` inside the current paragraph before applying a slash block command.
    pub fn delete_slash_prefix(&mut self) -> bool {
        let sel = self.state.selection();
        if !sel.empty() {
            return false;
        }
        let Ok(rpos) = self.state.doc().resolve(sel.head()) else {
            return false;
        };
        if rpos.parent().ty().name() != "paragraph" {
            return false;
        }
        let start = rpos.start(rpos.depth);
        let head = sel.head();
        if head <= start {
            return false;
        }
        let mut tr = self.state.tr();
        let _ = tr.delete(start, head);
        self.apply(tr)
    }

    /// Move caret by one word left or right inside the current textblock (or step across blocks).
    pub fn word_move(&mut self, forward: bool, extend: bool) -> bool {
        self.cancel_preedit();
        let sel = self.state.selection();
        let head = sel.head();
        let anchor = sel.anchor();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };
        if !rpos.parent().is_textblock() {
            return self.move_horizontal(forward, extend);
        }
        let block_start = rpos.start(rpos.depth);
        let parent = rpos.parent();
        let text = parent.text_content();
        let byte_pos = pm_offset_to_text_byte(parent, rpos.parent_offset);
        let next_byte = if forward {
            if byte_pos >= text.len() {
                return self.move_horizontal(true, extend);
            }
            let mut cur = byte_pos;
            while cur < text.len() {
                let ch = text[cur..].chars().next().unwrap();
                if !ch.is_whitespace() {
                    break;
                }
                cur += ch.len_utf8();
            }
            if cur < text.len() {
                let cls = crate::mv_core::editing::char_class(text[cur..].chars().next().unwrap());
                while cur < text.len() {
                    let ch = text[cur..].chars().next().unwrap();
                    if crate::mv_core::editing::char_class(ch) != cls {
                        break;
                    }
                    cur += ch.len_utf8();
                }
            }
            cur
        } else {
            if byte_pos == 0 {
                return self.move_horizontal(false, extend);
            }
            let mut cur = byte_pos;
            while cur > 0 {
                let (prev, ch) = text[..cur].char_indices().next_back().unwrap();
                if !ch.is_whitespace() {
                    break;
                }
                cur = prev;
            }
            if cur > 0 {
                let (_, ch0) = text[..cur].char_indices().next_back().unwrap();
                let cls = crate::mv_core::editing::char_class(ch0);
                while cur > 0 {
                    let (prev, ch) = text[..cur].char_indices().next_back().unwrap();
                    if crate::mv_core::editing::char_class(ch) != cls {
                        break;
                    }
                    cur = prev;
                }
            }
            cur
        };
        let target = block_start + text_byte_to_pm_offset(parent, next_byte);
        if extend {
            self.set_text_selection(anchor, target)
        } else {
            let moved = self.set_text_selection(target, target);
            self.commit_inline_markdown_at(head, Some(target));
            moved
        }
    }
    /// Select the word surrounding `pos` (for double-click).
    pub fn select_word_at(&mut self, pos: usize) -> bool {
        let Ok(rpos) = self.state.doc().resolve(pos) else {
            return false;
        };
        if !rpos.parent().is_textblock() {
            return false;
        }
        let block_start = rpos.start(rpos.depth);
        let parent = rpos.parent();
        let text = parent.text_content();
        if text.is_empty() {
            return self.set_text_selection(block_start, block_start);
        }
        let byte_idx = pm_offset_to_text_byte(parent, rpos.parent_offset).min(text.len());
        let Some(range) = crate::mv_core::editing::word_range_at(&text, byte_idx) else {
            return false;
        };
        self.set_text_selection(
            block_start + text_byte_to_pm_offset(parent, range.start),
            block_start + text_byte_to_pm_offset(parent, range.end),
        )
    }

    /// Select the entire textblock surrounding `pos` (for triple-click).
    pub fn select_block_at(&mut self, pos: usize) -> bool {
        let Ok(rpos) = self.state.doc().resolve(pos) else {
            return false;
        };
        if !rpos.parent().is_textblock() {
            return false;
        }
        self.set_text_selection(rpos.start(rpos.depth), rpos.end(rpos.depth))
    }

    /// Select the zero-based occurrence of `needle` used by a source search jump.
    pub fn select_text_match(&mut self, needle: &str, occurrence: usize) -> bool {
        let opts = crate::search::SearchOptions {
            case_sensitive: true,
            ..Default::default()
        };
        let Ok(ranges) = self.find_visual_matches(&opts, false, needle) else {
            return false;
        };
        ranges
            .get(occurrence)
            .is_some_and(|range| self.set_text_selection(range.start, range.end))
    }

    /// Visual WYSIWYG search across every rendered textblock in the ProseMirror tree.
    /// Matches against visible text (never hidden link URLs or Markdown escape backslashes)
    /// and returns exact ProseMirror UTF-16 document ranges.
    pub fn find_visual_matches(
        &self,
        opts: &crate::search::SearchOptions,
        scoped: bool,
        query: &str,
    ) -> Result<Vec<std::ops::Range<usize>>, String> {
        let sel_scope = scoped.then(|| {
            let s = self.selection();
            s.from()..s.to()
        });
        self.find_visual_matches_in_scope(opts, scoped, query, sel_scope)
    }

    pub fn find_visual_matches_in_scope(
        &self,
        opts: &crate::search::SearchOptions,
        scoped: bool,
        query: &str,
        sel_scope: Option<std::ops::Range<usize>>,
    ) -> Result<Vec<std::ops::Range<usize>>, String> {
        Self::find_in_doc(self.doc(), opts, scoped, query, sel_scope, || false)
    }

    pub(crate) fn find_in_doc(
        doc: &Node,
        opts: &crate::search::SearchOptions,
        scoped: bool,
        query: &str,
        sel_scope: Option<std::ops::Range<usize>>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<std::ops::Range<usize>>, String> {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        if scoped && sel_scope.as_ref().is_none_or(|r| r.is_empty()) {
            return Ok(Vec::new());
        }
        let re = crate::search::compile_pattern(query, opts.clone())?;

        let mut results = Vec::new();
        Self::walk_visual_text(doc, sel_scope.as_ref(), &mut |text, start| {
            if cancelled() {
                return;
            }
            let mut offsets = visual_offsets(text, start);
            for m in re.find_iter(text).filter(|m| !m.is_empty()) {
                if cancelled() {
                    break;
                }
                let range = offsets(m);
                if sel_scope
                    .as_ref()
                    .is_none_or(|scope| range.start >= scope.start && range.end <= scope.end)
                {
                    results.push(range);
                }
            }
        });
        Ok(results)
    }

    /// Re-evaluate captures in the original text so anchors and word
    /// boundaries keep their meaning. Reject stale or partial matches.
    pub fn expand_visual_matches(
        &self,
        re: &regex::Regex,
        ranges: &[std::ops::Range<usize>],
        replacement: &str,
    ) -> Option<Vec<String>> {
        self.try_expand_visual_matches(re, ranges, replacement)
            .ok()
            .flatten()
    }

    fn try_expand_visual_matches(
        &self,
        re: &regex::Regex,
        ranges: &[std::ops::Range<usize>],
        replacement: &str,
    ) -> Result<Option<Vec<String>>, ReplacementTooLarge> {
        let mut expanded = Vec::new();
        let mut remaining = crate::storage::MAX_DOC_BYTES as usize;
        let mut overflow = false;
        let scope = ranges
            .first()
            .zip(ranges.last())
            .map(|(first, last)| first.start..last.end);
        self.for_each_visual_text(scope.as_ref(), &mut |text, start| {
            if overflow {
                return;
            }
            let mut offsets = visual_offsets(text, start);
            for captures in re.captures_iter(text) {
                let m = captures.get(0).expect("full regex match");
                if !m.is_empty() && ranges.get(expanded.len()) == Some(&offsets(m)) {
                    let mut value = String::new();
                    if crate::search::append_captures(
                        re,
                        &captures,
                        replacement,
                        &mut value,
                        remaining,
                    )
                    .is_err()
                    {
                        overflow = true;
                        return;
                    }
                    remaining -= value.len();
                    expanded.push(value);
                }
            }
        });
        if overflow {
            return Err(ReplacementTooLarge);
        }
        Ok((expanded.len() == ranges.len()).then_some(expanded))
    }

    pub(crate) fn for_each_visual_text(
        &self,
        scope: Option<&std::ops::Range<usize>>,
        scan: &mut dyn FnMut(&str, usize),
    ) {
        Self::walk_visual_text(self.doc(), scope, scan);
    }

    fn walk_visual_text(
        doc: &Node,
        scope: Option<&std::ops::Range<usize>>,
        scan: &mut dyn FnMut(&str, usize),
    ) {
        fn walk(
            node: &Node,
            content_start: usize,
            scope: Option<&std::ops::Range<usize>>,
            text: &mut String,
            scan: &mut dyn FnMut(&str, usize),
        ) {
            if node.is_textblock() {
                if node.child_count() == 1
                    && let Some(s) = node.child(0).text()
                {
                    scan(s, content_start);
                    return;
                }
                // Text with different marks is contiguous. An inline atom has
                // distinct positions on either side, so stop the search there.
                text.clear();
                let mut start = content_start;
                let mut pm_pos = content_start;
                for i in 0..node.child_count() {
                    let child = node.child(i);
                    if let Some(s) = child.text() {
                        text.push_str(s);
                    } else if child.ty().name() == "hardBreak" {
                        text.push('\n');
                    } else {
                        if !text.is_empty() {
                            scan(text, start);
                        }
                        text.clear();
                        start = pm_pos + child.node_size();
                    }
                    pm_pos += child.node_size();
                }
                if !text.is_empty() {
                    scan(text, start);
                }
                return;
            }
            let mut pos = content_start;
            for child in node.content().iter() {
                if scope.is_some_and(|s| pos >= s.end) {
                    break;
                }
                let end = pos + child.node_size();
                // Skip unrelated subtrees, but preserve complete text for
                // anchors and word boundaries inside an intersecting block.
                if scope.is_none_or(|s| end > s.start) {
                    walk(child, pos + 1, scope, text, scan);
                }
                pos = end;
            }
        }
        walk(doc, 0, scope, &mut String::new(), scan);
    }

    /// Atomically replace one or more ProseMirror UTF-16 ranges with `replacement` in ONE
    /// single undoable transaction (preserving formatting marks and untouched blocks).
    pub fn replace_visual_matches(
        &mut self,
        ranges: &[std::ops::Range<usize>],
        replacement: &str,
    ) -> bool {
        self.try_replace_visual_matches(ranges, replacement, None, LineEndingPref::Preserve)
            .unwrap_or(false)
    }

    /// Apply all expanded regex replacements in document order as one undo step.
    pub fn replace_visual_matches_expanded(
        &mut self,
        ranges: &[std::ops::Range<usize>],
        replacements: &[String],
    ) -> bool {
        ranges.len() == replacements.len()
            && self
                .replace_visual_matches_with(
                    ranges,
                    |i| replacements[i].as_str(),
                    LineEndingPref::Preserve,
                )
                .unwrap_or(false)
    }

    pub fn try_replace_visual_matches(
        &mut self,
        ranges: &[std::ops::Range<usize>],
        replacement: &str,
        regex: Option<&regex::Regex>,
        ending: LineEndingPref,
    ) -> Result<bool, ReplacementTooLarge> {
        if let Some(re) = regex {
            let Some(expanded) = self.try_expand_visual_matches(re, ranges, replacement)? else {
                return Ok(false);
            };
            self.replace_visual_matches_with(ranges, |i| &expanded[i], ending)
        } else {
            self.replace_visual_matches_with(ranges, |_| replacement, ending)
        }
    }

    fn replace_visual_matches_with<'a>(
        &mut self,
        ranges: &[std::ops::Range<usize>],
        replacement: impl Fn(usize) -> &'a str,
        ending: LineEndingPref,
    ) -> Result<bool, ReplacementTooLarge> {
        let Some(first) = ranges.first() else {
            return Ok(false);
        };
        let mut budget = crate::storage::MAX_DOC_BYTES as usize;
        for i in 0..ranges.len() {
            budget = budget
                .checked_sub(replacement(i).len())
                .ok_or(ReplacementTooLarge)?;
        }
        // Cancelling composition changes document positions. Never apply
        // preedit ranges to the restored document.
        if self.preedit().is_some() {
            return Ok(false);
        }
        let doc_size = self.doc().content().size();
        if ranges.iter().any(|r| r.is_empty() || r.end > doc_size)
            || ranges.windows(2).any(|pair| pair[0].end > pair[1].start)
        {
            return Ok(false);
        }
        self.close_history();
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Paste);
        for (i, range) in ranges.iter().enumerate().rev() {
            let (Ok(start), Ok(end)) = (tr.doc().resolve(range.start), tr.doc().resolve(range.end))
            else {
                return Ok(false);
            };
            if !start.same_parent(&end) || !start.parent().is_textblock() {
                return Ok(false);
            }
            // Ordinary typing drops non-inclusive marks at their right edge.
            // A replacement instead inherits a link covering the entire match,
            // including the last character, never a link from the next run.
            let first = start.index(start.depth);
            let mut marks = start.parent().child(first).marks().to_vec();
            marks.retain(|mark| {
                mark.ty.spec().inclusive
                    || (first + 1..end.index_after(end.depth))
                        .all(|j| mark.is_in_set(start.parent().child(j).marks()))
            });
            // A shortcut or collapsed reference depends on the label. Spell
            // out its original reference before changing any part of the label.
            if let Some(link) = marks.iter_mut().find(|mark| mark.ty.name() == "link")
                && matches!(
                    link.attrs
                        .get("referenceKind")
                        .and_then(serde_json::Value::as_str),
                    Some("shortcut" | "collapsed")
                )
                && let Some((_, from, to)) =
                    crate::rich_editor::extensions::link::link_at(tr.doc(), range.start, &link.ty)
            {
                link.attrs.insert("referenceKind".into(), "full".into());
                if tr.add_mark(from, to, link.clone()).is_err() {
                    return Ok(false);
                }
            }
            tr.set_stored_marks(Some(marks));
            let before = tr.steps.len();
            tr.insert_text(replacement(i), Some(range.start), Some(range.end));
            if tr.steps.len() == before {
                return Ok(false);
            }
        }
        let end = first.start + utf16_len(replacement(0));
        if let Ok(r) = tr.doc().resolve(end.min(tr.doc().content().size())) {
            tr.set_selection(Selection::near(&r, -1));
        }
        // Escapes, links and block delimiters contribute to the actual file
        // size. Validate the staged document before committing history.
        let (candidate, _) = self.write_markdown_for(tr.doc());
        crate::search::check_saved_size(&candidate, ending)?;
        let ok = self.apply(tr);
        if ok {
            self.close_history();
        }
        Ok(ok)
    }
}

pub(super) fn u16_offset_to_byte(text: &str, u16_offset: usize) -> usize {
    let mut acc = 0usize;
    for (idx, ch) in text.char_indices() {
        if acc >= u16_offset {
            return idx;
        }
        acc += ch.len_utf16();
    }
    text.len()
}

/// Convert a UTF-8 byte offset within `block.text_content()` into the exact
/// ProseMirror position offset inside `block`, accounting for inline leaf/atom
/// nodes (e.g., `image`, `hardBreak`) that occupy 1 PM position even when their
/// `text_content()` length is 0.
pub(super) fn text_byte_to_pm_offset(block: &Node, target_byte: usize) -> usize {
    let mut seen_bytes = 0usize;
    let mut pm_off = 0usize;
    for i in 0..block.child_count() {
        let child = block.child(i);
        if let Some(t) = child.text() {
            let next_bytes = seen_bytes + t.len();
            if target_byte <= next_bytes {
                let rel = (target_byte - seen_bytes).min(t.len());
                // Snap safely to a char boundary if needed.
                let mut safe = rel;
                while safe > 0 && !t.is_char_boundary(safe) {
                    safe -= 1;
                }
                return pm_off + utf16_len(&t[..safe]);
            }
            seen_bytes = next_bytes;
            pm_off += child.node_size();
        } else {
            let lt = child.text_content();
            let next_bytes = seen_bytes + lt.len();
            if target_byte < next_bytes {
                return pm_off;
            }
            seen_bytes = next_bytes;
            pm_off += child.node_size();
        }
    }
    pm_off
}

/// Convert a ProseMirror `parent_offset` inside `block` into the corresponding
/// UTF-8 byte offset within `block.text_content()`.
pub(super) fn pm_offset_to_text_byte(block: &Node, target_pm: usize) -> usize {
    let mut seen_bytes = 0usize;
    let mut pm_off = 0usize;
    for i in 0..block.child_count() {
        let child = block.child(i);
        let size = child.node_size();
        if let Some(t) = child.text() {
            if target_pm <= pm_off + size {
                return seen_bytes + u16_offset_to_byte(t, target_pm - pm_off);
            }
            seen_bytes += t.len();
            pm_off += size;
        } else {
            if target_pm <= pm_off {
                return seen_bytes;
            }
            seen_bytes += child.text_content().len();
            pm_off += size;
        }
    }
    seen_bytes
}
