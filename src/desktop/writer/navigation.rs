//! Caret movement, line-edge jumps, hit-testing, and mouse drag selection.

use super::{BLOCKS, Changed, Writer};
use crate::mv_core::document::Selection;
use crate::mv_core::editing::source_line;
use gpui_kit::{prelude::*, *};

impl Writer {
    pub(super) fn finish_prose_navigation(
        &mut self,
        rev_before: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prose_overlay_dirty = true;
        if !self.read_only && self.prose.revision() != rev_before {
            self.after_prose_edit(window, cx);
        } else {
            self.changed(window, cx);
        }
    }

    pub(super) fn move_horizontal(
        &mut self,
        forward: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_card = None;
        self.caret_placed = true;
        self.caret_downstream = true;
        if self.uses_prose_canvas() {
            let rev_before = self.prose.revision();
            self.prose.move_horizontal(forward, extend);
            self.slash = None;
            self.finish_prose_navigation(rev_before, window, cx);
            return;
        }
        self.editor.horizontal(forward, extend);
        self.slash = None;
        self.changed(window, cx);
    }
    pub(super) fn move_vertical(
        &mut self,
        down: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_card = None;
        if self.table_picker {
            let (rows, cols) = self.slash_table_dims;
            self.insert_slash_table(rows, cols, window, cx);
            return;
        }
        if let Some(selected) = self.slash {
            let choices = self.choices();
            let count = choices.len();
            if count > 0 {
                let next = if down {
                    (selected + 1) % count
                } else {
                    (selected + count - 1) % count
                };
                self.slash = Some(next);
                // Account for group header rows inserted before `next` inside `slash-choices`
                let mut child_idx = next;
                let mut last_group = "";
                for &blk_idx in choices.iter().take(next + 1) {
                    let g = BLOCKS[blk_idx].group;
                    if g != last_group {
                        child_idx += 1;
                        last_group = g;
                    }
                }
                self.slash_scroll.scroll_to_item(child_idx);
                cx.notify();
            }
            return;
        }
        if let Some(selected) = self.wiki_suggest {
            let count = self.wiki_choices().len();
            if count > 0 {
                let next = if down {
                    (selected + 1) % count
                } else {
                    (selected + count - 1) % count
                };
                self.wiki_suggest = Some(next);
                cx.notify();
                return;
            }
        }
        if self.uses_prose_canvas() {
            self.caret_placed = true;
            self.prose.cancel_preedit();
            let head = self.prose.selection().head();
            let anchor = self.prose.selection().anchor();
            let moved = {
                let layout = self.prose_layout.borrow();
                let x = self.preferred_x.or_else(|| {
                    layout
                        .caret_bounds_with_affinity(head, self.caret_downstream)
                        .map(|b| b.left())
                });
                x.and_then(|x| {
                    layout
                        .move_vertical(head, self.caret_downstream, down, x)
                        .map(|(target, downstream)| (target, downstream, x))
                })
            };
            if let Some((target, downstream, x)) = moved {
                let rev_before = self.prose.revision();
                self.caret_downstream = downstream;
                self.prose
                    .set_text_selection(if extend { anchor } else { target }, target);
                if !extend && !self.read_only {
                    self.prose.commit_inline_markdown_at(head, Some(target));
                }
                self.finish_prose_navigation(rev_before, window, cx);
                self.preferred_x = Some(x);
                return;
            }
            self.changed(window, cx);
            return;
        }
        self.caret_placed = true;
        self.editor.cancel_composition();
        let selection = self.editor.selection();
        if let Some(bounds) = self.caret(selection.head) {
            let x = self.preferred_x.unwrap_or_else(|| bounds.left());
            let target = point(
                x,
                bounds.top()
                    + if down {
                        bounds.size.height * 1.15
                    } else {
                        -bounds.size.height * 0.65
                    },
            );
            let at = self.hit(target);
            let _ = self.editor.select(Selection {
                anchor: if extend { selection.anchor } else { at },
                head: at,
            });
            self.changed(window, cx);
            self.preferred_x = Some(x);
            return;
        }
        self.changed(window, cx);
    }
    pub(super) fn line_edge(
        &mut self,
        end: bool,
        extend: bool,
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.caret_placed = true;
        self.caret_downstream = !end;
        if self.uses_prose_canvas() {
            let rev_before = self.prose.revision();
            if whole {
                self.prose.cancel_preedit();
                let prev_head = self.prose.selection().head();
                let anchor = self.prose.selection().anchor();
                let max = self.prose.doc().content().size().saturating_sub(1).max(1);
                let target = if end { max } else { 1 };
                self.prose
                    .set_text_selection(if extend { anchor } else { target }, target);
                if !extend && !self.read_only {
                    self.prose
                        .commit_inline_markdown_at(prev_head, Some(target));
                }
            } else {
                self.prose.move_line_edge(end, extend);
            }
            self.finish_prose_navigation(rev_before, window, cx);
            if whole && self.read_only {
                self.reveal = false;
                let target = if end {
                    f32::from(self.scroll.max_offset().y).abs()
                } else {
                    0.
                };
                self.start_smooth_scroll(target, cx);
            }
            return;
        }
        self.editor.cancel_composition();
        let text = self.editor.committed_text();
        let s = self.editor.selection();
        let at = if whole {
            if end { text.len() } else { 0 }
        } else {
            let line = source_line(text, s.head);
            if end {
                line.content.end
            } else {
                line.content.start
            }
        };
        let _ = self.editor.select_native(Selection {
            anchor: if extend { s.anchor } else { at },
            head: at,
        });
        self.changed(window, cx);
    }
    pub(super) fn hit(&self, point: Point<Pixels>) -> usize {
        let Some(row) = self
            .layout
            .iter()
            .find(|r| point.y < r.origin.y + r.height)
            .or(self.layout.last())
        else {
            return 0;
        };
        let local = point - row.origin;
        let index = row
            .shape
            .closest_index_for_position(
                point_fn(local.x, local.y.max(px(0.)).min(row.height - px(1.))),
                row.line_height,
            )
            .unwrap_or_else(|i| i);
        (row.range.start + index).min(row.range.end)
    }
    pub(super) fn caret(&self, index: usize) -> Option<Bounds<Pixels>> {
        let row = self
            .layout
            .iter()
            .find(|r| r.range.contains(&index) || r.range.end == index)
            .or(self.layout.last())?;
        let position = row
            .shape
            .position_for_index(
                index.saturating_sub(row.range.start).min(row.shape.len()),
                row.line_height,
            )
            .unwrap_or_default();
        // Track the glyphs, not the line box: a heading's caret is taller and
        // a list item's shorter, each centered in its line.
        let height = (row.font_size * 1.25).min(row.line_height);
        let top = row.origin.y + position.y + (row.line_height - height) / 2.;
        Some(Bounds::new(
            point(row.origin.x + position.x, top),
            size(px(1.5), height),
        ))
    }
    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.scroll_anim = None;
        self.image_resize = None;
        self.selected_card = None;
        self.table_picker = false;
        if self.uses_prose_canvas() {
            self.prose.cancel_preedit();
            self.slash = None;
            self.focus(window, cx);
            let (direct_hit, hit_table, hit) = {
                let layout = self.prose_layout.borrow();
                (
                    layout.hit_test_block(event.position),
                    layout.table_at(event.position),
                    layout.pos_at_with_affinity(event.position),
                )
            };
            if !direct_hit && self.caret_placed && self.prose.in_raw_block() {
                self.caret_placed = false;
                self.dragging = false;
                self.drag_anchor = None;
                self.prose_overlay_dirty = true;
                self.changed(window, cx);
                return;
            }
            if !direct_hit && event.click_count >= 2 {
                // Double/triple-clicking in empty whitespace outside any text block
                // must never snap to a distant paragraph above/below and select its words.
                if !self.prose.selection().empty() {
                    let head = self.prose.selection().head();
                    self.prose.set_text_selection(head, head);
                }
                if self.prose.in_table() {
                    self.caret_placed = false;
                }
                self.dragging = false;
                self.drag_anchor = None;
                self.prose_overlay_dirty = true;
                self.changed(window, cx);
                return;
            }
            if !direct_hit && !event.modifiers.shift && !self.prose.selection().empty() {
                // Clicking empty whitespace outside any text block cleanly cancels
                // the current selection and dismisses the floating bubble menu.
                let head = self.prose.selection().head();
                self.prose.set_text_selection(head, head);
                if self.prose.in_table() {
                    self.caret_placed = false;
                }
                self.dragging = false;
                self.drag_anchor = None;
                self.prose_overlay_dirty = true;
                self.changed(window, cx);
                return;
            }
            if let Some((pos, _)) = hit
                && let Some(target_table) = self.prose.table_pos_at(pos)
                && hit_table != Some(target_table)
            {
                if self.prose.in_table() {
                    self.caret_placed = false;
                }
                self.dragging = false;
                self.drag_anchor = None;
                self.prose_overlay_dirty = true;
                self.changed(window, cx);
                return;
            }
            self.link_popover_dismissed_at = None;
            self.link_clicked_at = None;
            self.dragging = event.click_count == 1;
            self.drag_anchor = None;
            if let Some((pos, downstream)) = hit {
                let prev_head = self.prose.selection().head();
                let rev_before = self.prose.revision();
                self.caret_placed = true;
                self.caret_downstream = downstream;
                if event.click_count == 2 {
                    self.prose.select_word_at(pos);
                } else if event.click_count >= 3 {
                    self.prose.select_block_at(pos);
                } else {
                    let anchor = if event.modifiers.shift {
                        self.prose.selection_anchor_pos()
                    } else {
                        pos
                    };
                    if self.dragging {
                        self.drag_anchor = Some(anchor);
                    }
                    self.prose.set_text_selection(anchor, pos);
                    let mut effective_pos = pos;
                    if !event.modifiers.shift
                        && !self.read_only
                        && self.prose.commit_inline_markdown_at(prev_head, Some(pos))
                    {
                        effective_pos = self.prose.selection().head();
                        if self.dragging {
                            self.drag_anchor = Some(effective_pos);
                        }
                    }
                    let hit_target = if event.modifiers.shift {
                        None
                    } else {
                        self.hit_link_target_at(effective_pos, event.position, direct_hit)
                    };
                    if let Some((_, true)) = hit_target {
                        self.link_clicked_at = Some(effective_pos);
                    }
                    if (self.read_only || event.modifiers.control || event.modifiers.platform)
                        && let Some((target, _)) = hit_target
                        && let Some(safe_target) = sanitize_open_target(&target)
                    {
                        // Stop drag tracking so slight pointer jitter before mouse-up cannot
                        // yank selection back to the clicked link after `jump_to_heading`.
                        self.dragging = false;
                        self.drag_anchor = None;
                        if !self.read_only && self.prose.revision() != rev_before {
                            self.after_prose_edit(window, cx);
                        }
                        self.prose_overlay_dirty = true;
                        cx.emit(Changed::OpenTarget(safe_target));
                        cx.notify();
                        return;
                    }
                }
                self.finish_prose_navigation(rev_before, window, cx);
                return;
            }
            self.prose_overlay_dirty = true;
            self.changed(window, cx);
            return;
        }
        let index = self
            .editor
            .committed_display_offset(self.hit(event.position), false);
        self.editor.cancel_composition();
        self.slash = None;
        self.caret_placed = true;
        self.focus(window, cx);
        self.dragging = event.click_count == 1;
        let selection = self.editor.selection();
        let mut next = Selection {
            anchor: if event.modifiers.shift {
                selection.anchor
            } else {
                index
            },
            head: index,
        };
        if event.click_count == 2 {
            let text = self.editor.committed_text();
            if let Some(range) = crate::mv_core::editing::word_range_at(text, index) {
                next = Selection {
                    anchor: range.start,
                    head: range.end,
                };
            }
        } else if event.click_count >= 3 {
            let line = source_line(self.editor.committed_text(), index);
            next = Selection {
                anchor: line.content.start,
                head: line.content.end,
            };
        }
        let _ = self.editor.select(next);
        self.changed(window, cx);
    }
    pub(super) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut drag) = self.image_resize.take() {
            if event.pressed_button == Some(MouseButton::Left) && drag.valid_for(self) {
                drag.update(event.position);
                self.image_resize = Some(drag);
            }
            cx.notify();
            return;
        }
        if let Some(drag) = &mut self.block_drag {
            let dx = f32::from(event.position.x - drag.start_pos.x);
            let dy = f32::from(event.position.y - drag.start_pos.y);
            if !drag.dragging && (dx * dx + dy * dy).sqrt() > 2. {
                drag.dragging = true;
            }
            drag.current_pos = event.position;
            if drag.dragging {
                let total = self.prose.drag_unit_count();
                drag.drop_before = self
                    .prose_layout
                    .borrow()
                    .drop_before_for_y(event.position.y, total);
                cx.notify();
            }
            return;
        }
        if self.dragging {
            if event.pressed_button != Some(MouseButton::Left) {
                self.dragging = false;
                self.drag_anchor = None;
                return;
            }
            if self.uses_prose_canvas() {
                let hit = self
                    .prose_layout
                    .borrow()
                    .pos_at_with_affinity(event.position);
                if let Some((pos, downstream)) = hit {
                    self.caret_downstream = downstream;
                    let anchor = self
                        .drag_anchor
                        .unwrap_or_else(|| self.prose.selection_anchor_pos());
                    self.prose.set_text_selection(anchor, pos);
                    self.prose_overlay_dirty = true;
                    self.changed(window, cx);
                }
                return;
            }
            let at = self.hit(event.position);
            let _ = self.editor.select(Selection {
                anchor: self.editor.selection().anchor,
                head: at,
            });
            self.changed(window, cx);
            return;
        }
        // Flicker-free block hover tracking directly against measured top-block vertical bounds.
        if self.is_prose_mode() && !self.read_only && self.slash.is_none() {
            let viewport = self.scroll.bounds();
            let next = if viewport.contains(&event.position) {
                self.prose_layout.borrow().top_block_at_y(event.position.y)
            } else {
                None
            };
            if next != self.hovered_block {
                self.hovered_block = next;
                cx.notify();
            }
        }
        let next_hover_link = if self.uses_prose_canvas()
            && !self.dragging
            && self.block_drag.is_none()
            && self.slash.is_none()
            && (self.read_only || event.modifiers.control || event.modifiers.platform)
        {
            let viewport = self.scroll.bounds();
            if viewport.contains(&event.position) {
                let (direct_hit, hit) = {
                    let layout = self.prose_layout.borrow();
                    let direct = layout
                        .blocks
                        .iter()
                        .any(|b| b.bounds.contains(&event.position));
                    (direct, layout.pos_at_with_affinity(event.position))
                };
                hit.and_then(|(pos, _)| self.hit_link_target_at(pos, event.position, direct_hit))
                    .is_some()
            } else {
                false
            }
        } else {
            false
        };
        if next_hover_link != self.hovered_link {
            self.hovered_link = next_hover_link;
            cx.notify();
        }
    }
    pub(super) fn finish_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut drag) = self.image_resize.take() {
            drag.update(event.position);
            if drag.valid_for(self)
                && let Some(key) = drag.commit(&mut self.prose)
            {
                self.selected_card = Some(self.card_target(key));
                self.after_prose_edit(window, cx);
                self.reveal = false;
            }
            cx.notify();
            return;
        }
        if let Some(drag) = self.block_drag.take() {
            if drag.dragging
                && !self.read_only
                && self
                    .prose
                    .move_drag_unit_to(drag.from_index, drag.drop_before)
            {
                let landed = if drag.drop_before > drag.from_index {
                    drag.drop_before.saturating_sub(1)
                } else {
                    drag.drop_before
                };
                self.hovered_block = Some(landed);
                self.after_prose_edit(window, cx);
            } else {
                cx.notify();
            }
            self.focus(window, cx);
            return;
        }
        self.dragging = false;
        self.drag_anchor = None;
        if self.is_prose_mode() && !self.prose.selection().empty() {
            self.prose_overlay_dirty = true;
        }
        cx.emit(Changed::Selection);
        cx.notify();
    }
    fn hit_link_target_at(
        &self,
        pos: usize,
        pt: Point<Pixels>,
        direct_hit: bool,
    ) -> Option<(String, bool)> {
        if let Some((href, from, to)) = self.prose.link_span_at(pos) {
            let inside = self
                .prose_layout
                .borrow()
                .selection_rects(from, to)
                .into_iter()
                .any(|rect| rect_contains_with_pad(rect, pt, 2.0));
            return inside.then_some((href, true));
        }
        if !direct_hit {
            return None;
        }
        if let Some(wiki_target) = self.prose.wikilink_at(pos) {
            return Some((wiki_target, false));
        }
        self.prose
            .footnote_at(pos)
            .map(|fn_id| (format!("^{fn_id}"), false))
    }
}

fn rect_contains_with_pad(rect: Bounds<Pixels>, pt: Point<Pixels>, pad: f32) -> bool {
    let p = px(pad);
    pt.x >= rect.left() - p
        && pt.x <= rect.right() + p
        && pt.y >= rect.top() - p
        && pt.y <= rect.bottom() + p
}

fn sanitize_open_target(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let compact: String = trimmed
        .chars()
        .filter(|c| !c.is_control() && !c.is_ascii_whitespace())
        .collect();
    let lower = compact.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("data:")
    {
        return None;
    }
    Some(trimmed.to_owned())
}

pub(super) fn point_fn(x: Pixels, y: Pixels) -> Point<Pixels> {
    point(x, y)
}
