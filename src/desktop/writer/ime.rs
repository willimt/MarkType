//! Native IME / text-input protocol (`EntityInputHandler`) for `Writer`.

use super::source_surface::selection_rects;
use super::{Changed, Writer};
use crate::mv_core::document::{Selection, native_text_range};
use gpui_kit::{prelude::*, *};
use std::ops::Range;

impl EntityInputHandler for Writer {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = if self.is_prose_mode() {
            let (_, _, text) = self.prose.active_textblock_snapshot()?;
            std::borrow::Cow::Owned(text)
        } else {
            self.editor.display_text()
        };
        let (bytes, units) = native_text_range(&text, range);
        *actual = Some(units);
        Some(text[bytes].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if self.is_prose_mode() {
            let Range { start, end } = self.prose.active_textblock_range()?;
            let sel = self.prose.selection();
            let from = sel.from().clamp(start, end) - start;
            let to = sel.to().clamp(start, end) - start;
            return Some(UTF16Selection {
                range: from..to,
                reversed: sel.anchor() > sel.head(),
            });
        }
        let s = self.editor.selection();
        Some(UTF16Selection {
            range: self.editor.utf16_range(s.range()),
            reversed: s.anchor > s.head,
        })
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.caret_placed = true;
        if self.is_prose_mode() {
            if let Some(r) = self.prose.ime_document_range(range) {
                self.prose.set_text_selection(r.start, r.end);
                self.prose_overlay_dirty = true;
                self.changed(window, cx);
            }
            return;
        }
        let range = self.editor.byte_range(range);
        let _ = self.editor.select_native(Selection {
            anchor: range.start,
            head: range.end,
        });
        self.changed(window, cx);
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        if self.is_prose_mode() {
            return Some(self.prose.active_textblock_range()?.len());
        }
        Some(self.editor.display_text().encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if self.is_prose_mode() {
            let pre = self.prose.preedit()?;
            let Range { start, end } = self.prose.active_textblock_range()?;
            let from = pre.from.clamp(start, end) - start;
            let to = pre.to.clamp(start, end) - start;
            return Some(from..to);
        }
        self.editor
            .marked_range()
            .map(|r| self.editor.utf16_range(r))
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_prose_mode() {
            self.prose.cancel_preedit();
            if self.slash_resume {
                self.slash = Some(0);
                self.slash_resume = false;
            }
            self.changed(window, cx);
            return;
        }
        let _ = self.editor.commit_composition(None);
        if self.slash_resume {
            self.slash = Some(0);
            self.slash_resume = false;
        }
        self.changed(window, cx);
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_blocked {
            return;
        }
        if self.read_only {
            if !text.is_empty() {
                cx.emit(Changed::ReadOnlyHint);
            }
            return;
        }
        self.caret_placed = true;
        self.selected_card = None;
        if self.is_prose_mode() {
            let trigger = text == "/" && self.prose.can_open_slash();
            let had_preedit = self.prose.preedit().is_some();
            if had_preedit {
                self.prose.commit_preedit(text);
            } else {
                if let Some(r) = range.and_then(|r| self.prose.ime_document_range(r)) {
                    self.prose.set_text_selection(r.start, r.end);
                    if text.is_empty() && !r.is_empty() {
                        self.prose.delete_selection();
                    }
                }
                self.prose.insert_text_with_pairs(text, self.auto_pairs);
            }
            if trigger || self.slash_resume || self.slash.is_some() {
                self.slash = Some(0);
            }
            self.slash_resume = false;
            if self.slash.is_some() {
                self.slash_scroll.scroll_to_item(0);
            }
            self.after_prose_edit(window, cx);
            return;
        }
        let now = std::time::Instant::now();
        let before = self.editor.document.selection();
        if self.auto_pairs && range.is_none() && self.editor.pair_typed(text) {
            self.last_typing = None;
            self.changed(window, cx);
            return;
        }
        let revision = self.editor.document.revision();
        let typing = range.is_none()
            && self.editor.marked_range().is_none()
            && !text.is_empty()
            && !text.contains(['\r', '\n']);
        let group = typing
            && before.range().is_empty()
            && self.last_typing.is_some_and(|(time, version, head)| {
                now.duration_since(time).as_millis() < 750
                    && version == revision
                    && head == before.head
            });
        let trigger = text == "/" && self.editor.can_open_slash();
        let range = range.map(|r| self.editor.byte_range(r));
        let _ = self.editor.replace_native(range, text);
        if group {
            self.editor.document.coalesce_typing();
        }
        self.last_typing = typing.then_some((
            now,
            self.editor.document.revision(),
            self.editor.document.selection().head,
        ));
        if trigger || self.slash_resume || self.slash.is_some() {
            self.slash = Some(0)
        }
        self.slash_resume = false;
        if self.slash.is_some() {
            self.slash_scroll.scroll_to_item(0);
        }
        self.changed(window, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_blocked {
            return;
        }
        if self.read_only {
            if !text.is_empty() {
                cx.emit(Changed::ReadOnlyHint);
            }
            return;
        }
        self.caret_placed = true;
        if self.is_prose_mode() {
            if self.prose.preedit().is_none()
                && let Some(r) = range.and_then(|r| self.prose.ime_document_range(r))
            {
                self.prose.set_text_selection(r.start, r.end);
            }
            self.prose.set_preedit(text);
            if let Some(r) = selected
                && let Some(pre) = self.prose.preedit()
            {
                let (_, local) = native_text_range(&pre.text, r);
                let from = pre.from;
                self.prose
                    .set_text_selection(from + local.start, from + local.end);
            }
            self.slash_resume |= self.slash.is_some();
            self.slash = None;
            self.changed(window, cx);
            return;
        }
        let range = range.map(|r| self.editor.byte_range(r));
        let selection = selected.map(|r| native_text_range(text, r).0);
        let _ = self.editor.mark(range, text, selection);
        self.slash_resume |= self.slash.is_some();
        self.slash = None;
        self.changed(window, cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.is_prose_mode() {
            let head = self.prose.ime_document_range(range)?.start;
            return self
                .prose_layout
                .borrow()
                .caret_bounds_with_affinity(head, self.caret_downstream);
        }
        let range = self.editor.byte_range(range);
        self.caret(range.start)
    }
    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        if self.is_prose_mode() {
            let Some(sel) = self.prose.ime_document_range(range) else {
                return Vec::new();
            };
            return self
                .prose_layout
                .borrow()
                .selection_rects(sel.start, sel.end);
        }
        selection_rects(&self.layout, self.editor.byte_range(range))
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if self.is_prose_mode() {
            let pos = self.prose_layout.borrow().pos_at(point)?;
            let block = self.prose.active_textblock_range()?;
            return Some(pos.clamp(block.start, block.end) - block.start);
        }
        let at = self.hit(point);
        Some(self.editor.utf16_range(at..at).start)
    }
}
