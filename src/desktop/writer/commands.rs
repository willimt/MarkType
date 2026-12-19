//! Formatting, block/table editing, history, slash query filtering, and clipboard commands.

use super::{BLOCKS, Changed, SLASH_ORDER, Writer};
use crate::mv_core::document::Selection;
use crate::mv_core::editing::source_line;
use gpui_kit::{prelude::*, *};
use std::ops::Range;

impl Writer {
    pub fn format(&mut self, marker: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only {
            if self.is_prose_mode() {
                let cmd = match marker {
                    "**" => "toggleBold",
                    "*" | "_" => "toggleItalic",
                    "<u>" => "toggleUnderline",
                    "~~" => "toggleStrike",
                    "`" => "toggleCode",
                    "==" => "toggleHighlight",
                    _ => "",
                };
                if !cmd.is_empty() && self.prose.run_command(cmd, serde_json::Value::Null) {
                    self.after_prose_edit(window, cx);
                }
            } else {
                self.caret_placed = true;
                if marker == "<u>" {
                    let sel = self.editor.document.selection();
                    let range = sel.range();
                    let selected = self.editor.document.source()[range].to_owned();
                    let replacement = if selected.starts_with("<u>") && selected.ends_with("</u>") {
                        selected[3..selected.len() - 4].to_owned()
                    } else {
                        format!("<u>{selected}</u>")
                    };
                    let _ = self.editor.insert(&replacement);
                } else {
                    self.editor.format_inline(marker);
                }
                self.changed(window, cx);
            }
        }
        self.focus(window, cx);
    }
    pub fn heading_level(&mut self, level: u8, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.is_prose_mode() {
            if self
                .prose
                .run_command("toggleHeading", serde_json::json!({ "level": level }))
            {
                self.after_prose_edit(window, cx);
            }
        } else {
            let prefix = format!("{} ", "#".repeat(usize::from(level.clamp(1, 6))));
            self.caret_placed = true;
            self.editor.block(&prefix, "");
            self.changed(window, cx);
        }
        self.focus(window, cx);
    }
    pub fn move_active_block(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.is_prose_mode() {
            let idx = self.prose.active_top_block_index();
            if self.prose.move_top_block(idx, up) {
                self.after_prose_edit(window, cx);
            }
            self.focus(window, cx);
            return;
        }
        // Source mode: swap the active/selected line(s) with the line above or below in one undoable edit.
        self.editor.cancel_composition();
        let sel = self.editor.selection();
        let source = self.editor.committed_text();
        if let Some((range, replacement, next_sel)) = swap_source_lines(source, sel, up)
            && self
                .editor
                .document
                .replace_and_select(range, &replacement, next_sel)
                .is_ok()
        {
            self.editor.reproject();
            self.caret_placed = true;
            self.changed(window, cx);
        }
        self.focus(window, cx);
    }
    pub fn duplicate_active_block(
        &mut self,
        up: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if self.is_prose_mode() {
            if self.prose.duplicate_active_block(up) {
                self.after_prose_edit(window, cx);
            }
            self.focus(window, cx);
            return;
        }
        // Source mode: duplicate the current line above or below in one undoable edit.
        self.editor.cancel_composition();
        let text = self.editor.committed_text();
        let line = source_line(text, self.editor.selection().head);
        let content = &text[line.content.clone()];
        let (ins_at, payload) = if up {
            (line.content.start, format!("{content}{}", line.ending))
        } else {
            (line.content.end, format!("{}{content}", line.ending))
        };
        let _ = self.editor.select(Selection {
            anchor: ins_at,
            head: ins_at,
        });
        let _ = self.editor.insert(&payload);
        self.changed(window, cx);
    }
    pub(super) fn delete_to_line_edge(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if let Some(img_pos) = self.take_selected_card() {
            if self.is_prose_mode() && self.prose.delete_block_at(img_pos) {
                self.after_prose_edit(window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.is_prose_mode() {
            if self.prose.delete_to_line_edge(forward) {
                self.after_prose_edit(window, cx);
            }
            return;
        }
        self.caret_placed = true;
        self.editor.cancel_composition();
        let sel = self.editor.selection();
        if !sel.range().is_empty() {
            let _ = self.editor.insert("");
            self.changed(window, cx);
            return;
        }
        let head = sel.head;
        let line = source_line(self.editor.committed_text(), head);
        let (from, to) = if !forward {
            (line.content.start, head)
        } else {
            (head, line.content.end)
        };
        if from < to {
            let _ = self.editor.select(Selection {
                anchor: from,
                head: to,
            });
            let _ = self.editor.insert("");
        } else {
            self.editor.delete(forward);
        }
        self.changed(window, cx);
    }
    pub(super) fn delete_active_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(img_pos) = self.take_selected_card() {
            if self.is_prose_mode() && self.prose.delete_block_at(img_pos) {
                self.after_prose_edit(window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.is_prose_mode() {
            if self.prose.delete_active_block() {
                self.after_prose_edit(window, cx);
            }
            return;
        }
        self.caret_placed = true;
        self.editor.cancel_composition();
        let line = source_line(self.editor.committed_text(), self.editor.selection().head);
        let _ = self.editor.document.replace(line.deletion, "");
        self.editor.reproject();
        self.changed(window, cx);
    }
    pub(super) fn move_page(
        &mut self,
        down: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only && !extend {
            let page = (f32::from(self.scroll.bounds().size.height) - 36.).max(1.);
            let current = self
                .scroll_anim
                .map_or_else(|| f32::from(-self.scroll.offset().y), |anim| anim.target_y);
            self.reveal = false;
            self.start_smooth_scroll(current + if down { page } else { -page }, cx);
            return;
        }
        const PAGE_LINES: usize = 12;
        for _ in 0..PAGE_LINES {
            self.move_vertical(down, extend, window, cx);
        }
    }
    pub fn block(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only {
            if index == 10 && !self.table_picker {
                self.slash = None;
                self.table_picker = true;
                self.slash_table_dims = (3, 3);
                self.focus(window, cx);
                cx.notify();
                return;
            }
            if self.is_prose_mode() {
                if self.slash.is_some() || (index == 10 && self.table_picker) {
                    self.prose.delete_slash_prefix();
                    if matches!(index, 0 | 1 | 2 | 3 | 6 | 7 | 9 | 10 | 13 | 14..=18) {
                        self.prose.lift_out_of_list();
                    }
                }
                let changed = match index {
                    0 => self
                        .prose
                        .run_command("setParagraph", serde_json::Value::Null),
                    1 => self
                        .prose
                        .run_command("toggleHeading", serde_json::json!({ "level": 1 })),
                    2 => self
                        .prose
                        .run_command("toggleHeading", serde_json::json!({ "level": 2 })),
                    3 => self
                        .prose
                        .run_command("toggleHeading", serde_json::json!({ "level": 3 })),
                    4 => self
                        .prose
                        .run_command("toggleBulletList", serde_json::Value::Null),
                    5 => self
                        .prose
                        .run_command("toggleOrderedList", serde_json::Value::Null),
                    6 => self
                        .prose
                        .run_command("toggleBlockquote", serde_json::Value::Null),
                    7 => self
                        .prose
                        .run_command("toggleCodeBlock", serde_json::Value::Null),
                    8 => self
                        .prose
                        .run_command("toggleTaskList", serde_json::Value::Null),
                    9 => self
                        .prose
                        .run_command("setHorizontalRule", serde_json::Value::Null),
                    10 => {
                        let (rows, cols) = self.slash_table_dims;
                        self.prose.run_command(
                            "insertTable",
                            serde_json::json!({
                                "rows": rows.clamp(2, 12),
                                "cols": cols.clamp(1, 10),
                                "withHeaderRow": true
                            }),
                        )
                    }
                    11 => {
                        self.slash = None;
                        self.after_prose_edit(window, cx);
                        cx.emit(Changed::PickImage);
                        return;
                    }
                    12 => self.prose.insert_math_block(),
                    13 => self.prose.insert_mermaid_block(),
                    14 => self
                        .prose
                        .run_command("toggleHeading", serde_json::json!({ "level": 4 })),
                    15 => self.prose.insert_callout_block("[!NOTE]"),
                    16 => self.prose.insert_callout_block("[!TIP]"),
                    17 => self.prose.insert_callout_block("[!WARNING]"),
                    18 => self.prose.insert_frontmatter_block(),
                    op if op >= BLOCKS.len() => match op - BLOCKS.len() {
                        0 => self
                            .prose
                            .run_command("addRowAfter", serde_json::Value::Null),
                        1 => self
                            .prose
                            .run_command("addRowBefore", serde_json::Value::Null),
                        2 => self.prose.run_command("deleteRow", serde_json::Value::Null),
                        3 => self
                            .prose
                            .run_command("addColumnAfter", serde_json::Value::Null),
                        4 => self
                            .prose
                            .run_command("addColumnBefore", serde_json::Value::Null),
                        5 => self
                            .prose
                            .run_command("deleteColumn", serde_json::Value::Null),
                        6 => self.prose.set_table_column_align("left"),
                        7 => self.prose.set_table_column_align("center"),
                        8 => self.prose.set_table_column_align("right"),
                        9 | 10 => self.prose.sort_table_column(op - BLOCKS.len() == 10),
                        _ => false,
                    },
                    _ => false,
                };
                self.slash = None;
                self.table_picker = false;
                if changed {
                    self.after_prose_edit(window, cx);
                } else {
                    self.changed(window, cx);
                }
            } else {
                if index == 11 {
                    self.slash = None;
                    cx.emit(Changed::PickImage);
                    return;
                }
                if index == 10 {
                    let (rows, cols) = self.slash_table_dims;
                    let rows = rows.clamp(2, 12);
                    let cols = cols.clamp(1, 10);
                    let header = (1..=cols)
                        .map(|c| format!(" Col {c} "))
                        .collect::<Vec<_>>()
                        .join("|");
                    let sep = (0..cols).map(|_| " --- ").collect::<Vec<_>>().join("|");
                    let empty_row = (0..cols).map(|_| "     ").collect::<Vec<_>>().join("|");
                    let mut table = format!("|{header}|\n|{sep}|");
                    for _ in 1..rows {
                        table.push_str(&format!("\n|{empty_row}|"));
                    }
                    self.editor.block(&table, "");
                } else if index < BLOCKS.len() {
                    let block = &BLOCKS[index];
                    self.editor.block(block.prefix, block.suffix);
                } else {
                    self.table_op(index - BLOCKS.len());
                }
                self.caret_placed = true;
                self.slash = None;
                self.table_picker = false;
                self.changed(window, cx);
            }
        }
        self.focus(window, cx);
    }
    pub(in crate::desktop) fn insert_slash_table(
        &mut self,
        rows: usize,
        cols: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.slash_table_dims = (rows.clamp(2, 12), cols.clamp(1, 10));
        self.table_picker = true;
        self.block(10, window, cx);
    }
    pub fn table_context(&self) -> bool {
        if self.is_prose_mode() {
            return self.prose.in_table();
        }
        !self.read_only
            && self
                .editor
                .table_at(self.editor.document.selection().head)
                .is_some()
    }
    pub(super) fn table_op(&mut self, op: usize) {
        use crate::mv_core::markdown::Align;
        let head = self.editor.document.selection().head;
        let Some(table) = self.editor.table_at(head) else {
            return;
        };
        let (row, column) = self.editor.table_cell_at(table, head).unwrap_or((None, 0));
        let _ = match op {
            0 => self.editor.table_insert_row(table, row),
            1 => match row {
                Some(row) => self.editor.table_insert_row(table, row.checked_sub(1)),
                None => Ok(false),
            },
            2 => match row {
                Some(row) => self.editor.table_delete_row(table, row),
                None => Ok(false),
            },
            3 => self.editor.table_insert_column(table, column + 1),
            4 => self.editor.table_insert_column(table, column),
            5 => self.editor.table_delete_column(table, column),
            6 => self.editor.table_align(table, column, Align::Left),
            7 => self.editor.table_align(table, column, Align::Center),
            8 => self.editor.table_align(table, column, Align::Right),
            9 | 10 => self.editor.table_sort(table, column, op == 10),
            _ => Ok(false),
        };
    }
    pub fn history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only {
            self.selected_card = None;
            if self.is_prose_mode() {
                let changed = if redo {
                    self.prose.redo()
                } else {
                    self.prose.undo()
                };
                self.slash = None;
                self.table_picker = false;
                if changed {
                    self.after_prose_edit(window, cx);
                } else {
                    self.changed(window, cx);
                }
            } else {
                self.caret_placed = true;
                if redo {
                    self.editor.redo()
                } else {
                    self.editor.undo()
                };
                self.slash = None;
                self.changed(window, cx);
            }
        }
        self.focus(window, cx);
    }
    pub fn select_source(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.cancel_composition();
        self.prose.cancel_preedit();
        if self.uses_prose_canvas() {
            let source = self.editor.document.source();
            if let Some(needle) = source.get(range.clone()).filter(|s| !s.is_empty()) {
                let occurrence = source[..range.start].matches(needle).count();
                self.prose.select_text_match(needle, occurrence);
                self.prose_overlay_dirty = true;
            }
        }
        let _ = self.editor.document.select(Selection {
            anchor: range.start,
            head: range.end,
        });
        self.changed(window, cx);
        self.reveal = true;
    }
    pub(super) fn slash_query(&self) -> Option<String> {
        if self.is_prose_mode() {
            return self.prose.current_slash_query();
        }
        let text = self.editor.text();
        let head = self.editor.selection().head;
        let start = text[..head].rfind('\n').map_or(0, |i| i + 1);
        text[start..head]
            .strip_prefix('/')
            .filter(|q| q.len() < 48 && !q.contains(' '))
            .map(str::to_lowercase)
    }
    pub(super) fn choices(&self) -> Vec<usize> {
        let query = self.slash_query().unwrap_or_default();
        SLASH_ORDER
            .into_iter()
            .filter(|&index| {
                let b = &BLOCKS[index];
                b.keywords.to_lowercase().contains(&query)
                    || (1..=4).contains(&index) && query == format!("h{index}")
                    || (index == 14 && query == "h4")
            })
            .collect()
    }
    pub(super) fn sync_wiki_suggest(&mut self) {
        if self.read_only
            || self.slash.is_some()
            || self.wiki_targets.is_empty()
            || self.editor.marked_range().is_some()
            || self.prose.preedit().is_some()
        {
            self.wiki_suggest = None;
            return;
        }
        if self.wiki_query().is_some() {
            let count = self.wiki_choices().len();
            self.wiki_suggest = (count > 0).then(|| self.wiki_suggest.unwrap_or(0).min(count - 1));
        } else {
            self.wiki_suggest = None;
        }
    }
    pub(super) fn wiki_query(&self) -> Option<String> {
        if self.read_only || self.slash.is_some() {
            return None;
        }
        if self.is_prose_mode() {
            let sel = self.prose.selection();
            if !sel.empty() || self.prose.in_code_block() || self.prose.is_mark_active("code") {
                return None;
            }
            let pos = self.prose.doc().resolve(sel.head()).ok()?;
            let prefix = pos
                .parent()
                .text_between(0, pos.parent_offset, None, Some("\u{fffc}"));
            return extract_wiki_query(&prefix);
        }
        let sel = self.editor.document.selection();
        if sel.head != sel.anchor
            || self
                .editor
                .projection()
                .syntax
                .codes
                .iter()
                .any(|b| b.full.contains(&sel.head))
        {
            return None;
        }
        let text = self.markdown_source();
        let line_start = text[..sel.head].rfind('\n').map_or(0, |i| i + 1);
        extract_wiki_query(&text[line_start..sel.head])
    }
    pub(super) fn wiki_choices(&self) -> Vec<usize> {
        let Some(query) = self.wiki_query() else {
            return Vec::new();
        };
        let q = query.trim().to_lowercase();
        let mut ranked: Vec<(u8, usize)> = Vec::new();
        for (idx, (target, hint)) in self.wiki_targets.iter().enumerate() {
            if q.is_empty() {
                ranked.push((0, idx));
                continue;
            }
            let tl = target.to_lowercase();
            let hl = hint.to_lowercase();
            if tl.starts_with(&q) {
                ranked.push((0, idx));
            } else if tl.contains(&q) {
                ranked.push((1, idx));
            } else if hl.contains(&q) {
                ranked.push((2, idx));
            }
        }
        ranked.sort_by_key(|&(rank, idx)| (rank, idx));
        ranked.into_iter().take(12).map(|(_, idx)| idx).collect()
    }
    pub(in crate::desktop) fn accept_wiki_choice(
        &mut self,
        target_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((target, _)) = self.wiki_targets.get(target_idx).cloned() else {
            return false;
        };
        let Some(query) = self.wiki_query() else {
            return false;
        };
        let remove = format!("[[{query}");
        let replacement = format!("[[{target}]]");
        self.wiki_suggest = None;
        if self.is_prose_mode() {
            let head = self.prose.selection().head();
            let Some(start) = head.checked_sub(remove.encode_utf16().count()) else {
                return false;
            };
            if self.prose.doc().text_between(start, head, None, None) != remove {
                return false;
            }
            self.prose.set_text_selection(start, head);
            if self.prose.paste_plain_text(&replacement) {
                self.after_prose_edit(window, cx);
                return true;
            }
            self.prose.set_text_selection(head, head);
            return false;
        }
        let mut selection = self.editor.document.selection();
        let Some(start) = selection.head.checked_sub(remove.len()) else {
            return false;
        };
        if self.markdown_source().get(start..selection.head) != Some(remove.as_str()) {
            return false;
        }
        selection.anchor = start;
        let changed = self
            .editor
            .replace(selection, &replacement)
            .unwrap_or_default();
        if changed {
            self.caret_placed = true;
            self.changed(window, cx);
        }
        changed
    }
    pub(in crate::desktop) fn has_selection(&self) -> bool {
        if self.uses_prose_canvas() {
            self.selected_card_pos().is_some() || !self.prose.selection().empty()
        } else {
            !self.editor.document.selection().range().is_empty()
        }
    }

    pub(in crate::desktop) fn cut_current_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy(true, window, cx);
    }

    pub(in crate::desktop) fn copy_current_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy(false, window, cx);
    }

    pub(in crate::desktop) fn select_all_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_card = None;
        if self.uses_prose_canvas() {
            self.prose.select_all();
            self.prose_overlay_dirty = true;
            self.changed(window, cx);
            self.reveal = false;
            return;
        }
        self.editor.cancel_composition();
        let len = self.editor.text().len();
        let _ = self.editor.select(Selection {
            anchor: 0,
            head: len,
        });
        self.changed(window, cx);
        self.reveal = false;
    }

    pub(in crate::desktop) fn insert_paragraph_above(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if self.is_prose_mode() {
            let ok = if let Some(img_pos) = self.take_selected_card() {
                self.prose.insert_paragraph_before_block(img_pos)
            } else {
                self.prose.insert_paragraph_before_active()
            };
            if ok {
                self.after_prose_edit(window, cx);
            }
            return;
        }
        let head = self.editor.document.selection().head;
        let src = self.editor.document.source();
        let line = source_line(src, head);
        let line_start = line.content.start;
        let _ = self.editor.document.select(Selection::caret(line_start));
        let _ = self.editor.insert(&line.ending.repeat(2));
        let _ = self.editor.document.select(Selection::caret(line_start));
        self.changed(window, cx);
    }

    pub(in crate::desktop) fn insert_paragraph_below(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if self.is_prose_mode() {
            let ok = if let Some(img_pos) = self.take_selected_card() {
                self.prose.continue_after_block(img_pos)
            } else {
                self.prose.insert_paragraph_after_active()
            };
            if ok {
                self.after_prose_edit(window, cx);
            }
            return;
        }
        let head = self.editor.document.selection().head;
        let src = self.editor.document.source();
        let line = source_line(src, head);
        let _ = self
            .editor
            .document
            .select(Selection::caret(line.content.end));
        let _ = self.editor.insert(&line.ending.repeat(2));
        self.changed(window, cx);
    }

    pub(in crate::desktop) fn paste_from_clipboard(
        &mut self,
        plain: bool,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        if self.read_only || self.input_blocked {
            return;
        }
        let clipboard_item = c.read_from_clipboard();
        if plain {
            if let Some(text) = clipboard_item.as_ref().and_then(|item| item.text()) {
                self.slash = None;
                if self.is_prose_mode() {
                    if self.prose.paste_plain_text(&text) {
                        self.after_prose_edit(w, c);
                    }
                } else {
                    self.caret_placed = true;
                    let _ = self.editor.insert(&text);
                    self.changed(w, c);
                }
            }
            return;
        }
        let entries = clipboard_item
            .as_ref()
            .map_or(&[][..], |item| item.entries());
        let text = clipboard_item.as_ref().and_then(|item| item.text());
        if let Some(plain) = preferred_clipboard_text(entries, text.as_deref()) {
            let in_code = if self.is_prose_mode() {
                self.prose.in_code_block()
            } else {
                let head = self.editor.document.selection().head;
                self.editor
                    .projection()
                    .syntax
                    .codes
                    .iter()
                    .any(|b| b.full.contains(&head))
            };
            let table = self.is_prose_mode() && self.prose.in_table();
            let convert = self.smart_paste && !table && !in_code;
            let html = (convert && !plain.contains('\t'))
                .then(marktype_win::clipboard::read_clipboard_html)
                .flatten();
            let md = convert
                .then(|| self.prose.clipboard_markdown(plain, html.as_deref()))
                .flatten();
            self.slash = None;
            let content = md.as_deref().unwrap_or(plain);
            if self.is_prose_mode() {
                let changed = if table && plain.contains('\t') {
                    self.prose.paste_plain_text(plain)
                } else {
                    self.prose
                        .paste_markdown(content, self.smart_paste && md.is_none() && html.is_none())
                };
                if changed {
                    self.after_prose_edit(w, c);
                }
            } else {
                self.caret_placed = true;
                let _ = self.editor.insert(content);
                self.changed(w, c);
            }
            return;
        }
        if let Some(event) = clipboard_image(entries) {
            if self.prose.preedit().is_none() && self.editor.marked_range().is_none() {
                self.slash = None;
                c.emit(event);
            }
            return;
        }
        // Standard text / rich Markdown paste
        if let Some(text) = text {
            self.slash = None;
            if self.is_prose_mode() {
                if self.prose.paste_markdown(&text, self.smart_paste) {
                    self.after_prose_edit(w, c);
                }
                return;
            }
            self.caret_placed = true;
            let _ = self.editor.insert(&text);
            self.changed(w, c);
        }
    }

    pub(super) fn copy(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.uses_prose_canvas() {
            if let Some(img_pos) = self.selected_card_pos() {
                if let Some(md) = self.prose.block_markdown_at(img_pos) {
                    cx.write_to_clipboard(ClipboardItem::new_string(md));
                    if cut && !self.read_only {
                        self.selected_card = None;
                        if self.prose.delete_block_at(img_pos) {
                            self.after_prose_edit(window, cx);
                        }
                    }
                }
                return;
            }
            self.prose.cancel_preedit();
            let text = self.prose.selected_markdown();
            if text.is_empty() {
                // VS Code / Typora ergonomics: Copy or Cut with empty selection targets the active block.
                if let Some(pos) = self.prose.active_top_block_pos()
                    && let Some(md) = self.prose.block_markdown_at(pos)
                    && !md.is_empty()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(md));
                    if cut && !self.read_only && self.prose.delete_block_at(pos) {
                        self.after_prose_edit(window, cx);
                    }
                }
                return;
            }
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            if cut && !self.read_only && self.prose.delete_selection() {
                self.after_prose_edit(window, cx);
            }
            return;
        }
        self.editor.cancel_composition();
        let selection = self.editor.document.selection();
        if selection.range().is_empty() {
            let text = self.editor.document.source();
            let line = source_line(text, selection.head);
            if line.content.is_empty() {
                return;
            }
            cx.write_to_clipboard(ClipboardItem::new_string(text[line.content].to_owned()));
            if cut && !self.read_only {
                let _ = self.editor.document.replace(line.deletion, "");
                self.editor.reproject();
                self.changed(window, cx);
            }
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.editor.document.source()[selection.range()].to_owned(),
        ));
        if cut && !self.read_only {
            let _ = self.editor.insert("");
            self.changed(window, cx);
        }
    }
    pub(super) fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(img_pos) = self.take_selected_card() {
            if self.is_prose_mode() && self.prose.continue_after_block(img_pos) {
                self.after_prose_edit(window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.table_picker {
            let (rows, cols) = self.slash_table_dims;
            self.insert_slash_table(rows, cols, window, cx);
            return;
        }
        if let Some(selected) = self.slash {
            if let Some(&index) = self.choices().get(selected) {
                self.block(index, window, cx);
            }
            return;
        }
        if let Some(selected) = self.wiki_suggest {
            let choices = self.wiki_choices();
            if let Some(&target_idx) = choices.get(selected).or_else(|| choices.first()) {
                self.accept_wiki_choice(target_idx, window, cx);
                return;
            }
        }
        if self.is_prose_mode() {
            let handled = self.prose.handle_key("Enter")
                || (self.prose.in_code_block() && self.prose.insert_text("\n"));
            if handled {
                self.after_prose_edit(window, cx);
            }
            return;
        }
        self.caret_placed = true;
        let _ = self.editor.enter();
        self.changed(window, cx);
    }
}

// A browser or spreadsheet can offer a bitmap preview alongside the text.
// Choosing the representation must be independent of smart conversion: even
// with conversion disabled, text must never trigger a screenshot upload.
fn preferred_clipboard_text<'a>(
    entries: &[ClipboardEntry],
    text: Option<&'a str>,
) -> Option<&'a str> {
    text.filter(|s| {
        !s.trim().is_empty()
            && !entries
                .iter()
                .any(|e| matches!(e, ClipboardEntry::ExternalPaths(_)))
    })
}

fn clipboard_image(entries: &[ClipboardEntry]) -> Option<Changed> {
    use crate::desktop::media::{ImagePayload, MediaFormat, is_image_path};

    // Windows may offer a file list and a bitmap preview of the same copy.
    // Keep the whole list on the local file path, never upload its preview.
    let mut files = Vec::new();
    let mut has_files = false;
    for entry in entries {
        if let ClipboardEntry::ExternalPaths(ext) = entry {
            has_files |= !ext.paths().is_empty();
            files.extend(ext.paths().iter().filter(|p| is_image_path(p)).cloned());
        }
    }
    if has_files {
        return (!files.is_empty()).then_some(Changed::PasteImageFiles(files));
    }

    let bitmap = |bytes, format| {
        Changed::PasteImage(std::sync::Arc::new(ImagePayload {
            bytes,
            format,
            alt: "image".into(),
            original_name: None,
        }))
    };
    for entry in entries {
        let ClipboardEntry::Image(img) = entry else {
            continue;
        };
        if img.bytes.is_empty() {
            continue;
        }
        if let Some(format) = MediaFormat::sniff(&img.bytes, None).or(match img.format {
            ImageFormat::Png => Some(MediaFormat::Png),
            ImageFormat::Jpeg => Some(MediaFormat::Jpeg),
            ImageFormat::Webp => Some(MediaFormat::Webp),
            ImageFormat::Gif => Some(MediaFormat::Gif),
            ImageFormat::Svg => Some(MediaFormat::Svg),
            _ => None,
        }) {
            return Some(bitmap(img.bytes.clone(), format));
        }
        if (img.format == ImageFormat::Bmp || img.bytes.starts_with(b"BM"))
            && let Some(png) = transcode_bmp_to_png(&img.bytes)
        {
            return Some(bitmap(png, MediaFormat::Png));
        }
    }
    // Native Windows bitmap/DIB fallback for Snipping Tool and Win+Shift+S.
    #[cfg(target_os = "windows")]
    if let Ok(Some(png)) = marktype_win::clipboard::read_clipboard_image_png()
        && !png.is_empty()
    {
        return Some(bitmap(png, MediaFormat::Png));
    }
    None
}

/// Transcode a Windows clipboard BMP (`CF_DIB` wrapped with a 14-byte `BM` header)
/// into a compact lossless PNG so direct screenshot pastes work seamlessly.
pub(super) fn transcode_bmp_to_png(bmp: &[u8]) -> Option<Vec<u8>> {
    if bmp.len() < 54 || &bmp[0..2] != b"BM" {
        return None;
    }
    let pixel_offset = u32::from_le_bytes(bmp[10..14].try_into().ok()?) as usize;
    let dib_size = u32::from_le_bytes(bmp[14..18].try_into().ok()?) as usize;
    if dib_size < 40 || pixel_offset >= bmp.len() {
        return None;
    }
    let width_i32 = i32::from_le_bytes(bmp[18..22].try_into().ok()?);
    let height_i32 = i32::from_le_bytes(bmp[22..26].try_into().ok()?);
    if width_i32 <= 0 || height_i32 == 0 {
        return None;
    }
    let width = width_i32 as u32;
    let height = height_i32.unsigned_abs();
    if width > 16_384 || height > 16_384 {
        return None;
    }
    let top_down = height_i32 < 0;
    let bit_count = u16::from_le_bytes(bmp[28..30].try_into().ok()?);
    let compression = u32::from_le_bytes(bmp[30..34].try_into().ok()?);
    if !matches!((bit_count, compression), (24, 0) | (32, 0 | 3)) {
        return None;
    }

    let bpp = (bit_count / 8) as usize;
    let row_stride = ((width as usize) * bpp).div_ceil(4) * 4;
    let required = pixel_offset.checked_add(row_stride.checked_mul(height as usize)?)?;
    if bmp.len() < required {
        return None;
    }

    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    let mut any_nonzero_alpha = false;
    for y in 0..(height as usize) {
        let src_row_idx = if top_down {
            y
        } else {
            (height as usize) - 1 - y
        };
        let src_row = &bmp[pixel_offset + src_row_idx * row_stride..];
        let dst_row = &mut rgba[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
        for x in 0..(width as usize) {
            let s = x * bpp;
            let d = x * 4;
            dst_row[d] = src_row[s + 2]; // R
            dst_row[d + 1] = src_row[s + 1]; // G
            dst_row[d + 2] = src_row[s]; // B
            let a = if bpp == 4 { src_row[s + 3] } else { 255 };
            if a != 0 {
                any_nonzero_alpha = true;
            }
            dst_row[d + 3] = a;
        }
    }
    // Windows CF_DIB screenshots (Snipping Tool / PrintScreen / WeChat) commonly leave
    // the alpha channel zeroed on 32-bit bitmaps; treat an all-zero alpha channel as opaque.
    if bpp == 4 && !any_nonzero_alpha {
        for chunk in rgba.as_chunks_mut::<4>().0 {
            chunk[3] = 255;
        }
    }

    let mut png_bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
    image::ImageEncoder::write_image(
        encoder,
        &rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )
    .ok()?;
    Some(png_bytes)
}

#[cfg(test)]
mod paste_tests {
    use super::*;
    use std::path::PathBuf;

    #[::core::prelude::v1::test]
    fn text_with_bitmap_is_never_uploaded_even_with_conversion_disabled() {
        let bitmap = ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, vec![1]));
        let previews = [bitmap.clone()];
        for text in ["a\tb\n1\t2", "正文", "https://example.org"] {
            assert_eq!(preferred_clipboard_text(&previews, Some(text)), Some(text));
        }
        assert!(preferred_clipboard_text(&previews, None).is_none());
        assert!(preferred_clipboard_text(&previews, Some("  ")).is_none());
        let files = ClipboardEntry::ExternalPaths(ExternalPaths(
            [PathBuf::from("a.png")].into_iter().collect(),
        ));
        assert!(preferred_clipboard_text(&[files, bitmap], Some("a.png")).is_none());
    }

    #[::core::prelude::v1::test]
    fn file_list_wins_over_its_bitmap_preview_in_either_order() {
        let bitmap = ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, vec![1]));
        let paths = [PathBuf::from("one.png"), PathBuf::from("two.jpg")];
        let files = ClipboardEntry::ExternalPaths(ExternalPaths(paths.iter().cloned().collect()));
        for entries in [[bitmap.clone(), files.clone()], [files, bitmap.clone()]] {
            let Some(Changed::PasteImageFiles(found)) = clipboard_image(&entries) else {
                panic!("the preview must not be treated as a screenshot")
            };
            assert_eq!(found, paths);
        }
        assert!(matches!(
            clipboard_image(&[bitmap]),
            Some(Changed::PasteImage(_))
        ));
    }
}

fn extract_wiki_query(prefix: &str) -> Option<String> {
    let (_, after) = prefix.rsplit_once("[[")?;
    if after.contains("]]") || after.contains(['\n', '\r']) || after.chars().count() >= 64 {
        return None;
    }
    Some(after.to_owned())
}

struct SourceSpanLine<'a> {
    start: usize,
    end: usize,
    content: &'a str,
    ending: &'a str,
}

fn swap_source_lines(
    text: &str,
    sel: Selection,
    up: bool,
) -> Option<(std::ops::Range<usize>, String, Selection)> {
    let mut lines = Vec::new();
    let mut offset = 0usize;
    for chunk in text.split_inclusive('\n') {
        let end = offset + chunk.len();
        let (content, ending) = if let Some(s) = chunk.strip_suffix("\r\n") {
            (s, "\r\n")
        } else if let Some(s) = chunk.strip_suffix('\n') {
            (s, "\n")
        } else {
            (chunk, "")
        };
        lines.push(SourceSpanLine {
            start: offset,
            end,
            content,
            ending,
        });
        offset = end;
    }
    if text.is_empty() || text.ends_with('\n') {
        lines.push(SourceSpanLine {
            start: text.len(),
            end: text.len(),
            content: "",
            ending: "",
        });
    }
    if lines.len() < 2 {
        return None;
    }

    let sel_from = sel.anchor.min(sel.head).min(text.len());
    let sel_to = sel.anchor.max(sel.head).min(text.len());
    let effective_to = if sel_to > sel_from && text[..sel_to].ends_with('\n') {
        sel_to - 1
    } else {
        sel_to
    };

    let first_idx = lines
        .partition_point(|l| l.end <= sel_from)
        .min(lines.len() - 1);
    let last_idx = lines
        .partition_point(|l| l.end <= effective_to)
        .min(lines.len() - 1)
        .max(first_idx);

    let (span_start, span_end, out, next_anchor, next_head) = if up {
        if first_idx == 0 {
            return None;
        }
        let neighbor = &lines[first_idx - 1];
        let block = &lines[first_idx..=last_idx];
        let sep_ending = neighbor.ending;
        let tail_ending = block.last()?.ending;
        let mut out = String::with_capacity(block.last()?.end - neighbor.start);
        for (idx, line) in block.iter().enumerate() {
            out.push_str(line.content);
            out.push_str(if idx + 1 == block.len() {
                sep_ending
            } else {
                line.ending
            });
        }
        out.push_str(neighbor.content);
        out.push_str(tail_ending);

        let delta = neighbor.content.len() + sep_ending.len();
        let span_start = neighbor.start;
        let span_end = block.last()?.end;
        let limit = span_start + out.len();
        (
            span_start,
            span_end,
            out,
            sel.anchor.saturating_sub(delta).clamp(span_start, limit),
            sel.head.saturating_sub(delta).clamp(span_start, limit),
        )
    } else {
        if last_idx + 1 >= lines.len() {
            return None;
        }
        let block = &lines[first_idx..=last_idx];
        let neighbor = &lines[last_idx + 1];
        let sep_ending = block.last()?.ending;
        let tail_ending = neighbor.ending;
        let mut out = String::with_capacity(neighbor.end - block[0].start);
        out.push_str(neighbor.content);
        out.push_str(sep_ending);
        for (idx, line) in block.iter().enumerate() {
            out.push_str(line.content);
            out.push_str(if idx + 1 == block.len() {
                tail_ending
            } else {
                line.ending
            });
        }

        let delta = neighbor.content.len() + sep_ending.len();
        let span_start = block[0].start;
        let span_end = neighbor.end;
        let limit = span_start + out.len();
        (
            span_start,
            span_end,
            out,
            sel.anchor.saturating_add(delta).clamp(span_start, limit),
            sel.head.saturating_add(delta).clamp(span_start, limit),
        )
    };

    Some((
        span_start..span_end,
        out,
        Selection {
            anchor: next_anchor,
            head: next_head,
        },
    ))
}

#[cfg(test)]
mod source_move_tests {
    use super::*;

    fn apply_swap(
        text: &str,
        anchor: usize,
        head: usize,
        up: bool,
    ) -> Option<(String, usize, usize)> {
        let (range, repl, sel) = swap_source_lines(text, Selection { anchor, head }, up)?;
        let mut s = text.to_string();
        s.replace_range(range, &repl);
        Some((s, sel.anchor, sel.head))
    }

    #[::core::prelude::v1::test]
    fn swaps_single_and_multi_line_blocks_with_eof_and_crlf() {
        assert_eq!(apply_swap("a\nb\nc", 0, 0, true), None);
        assert_eq!(apply_swap("a\nb\nc", 4, 4, false), None);

        let (s, a, h) = apply_swap("one\ntwo\nthree", 5, 6, true).unwrap();
        assert_eq!(s, "two\none\nthree");
        assert_eq!((a, h), (1, 2));

        let (s, a, h) = apply_swap("a\nb", 0, 1, false).unwrap();
        assert_eq!(s, "b\na");
        assert_eq!((a, h), (2, 3));

        let (s, a, h) = apply_swap("b\r\na", 3, 4, true).unwrap();
        assert_eq!(s, "a\r\nb");
        assert_eq!((a, h), (0, 1));

        let (s, a, h) = apply_swap("x\nabc\n12\ny\n", 2, 7, false).unwrap();
        assert_eq!(s, "x\ny\nabc\n12\n");
        assert_eq!((a, h), (4, 9));
    }

    #[::core::prelude::v1::test]
    fn extracts_open_wiki_query_and_rejects_closed_or_multiline() {
        assert_eq!(extract_wiki_query("参见 [["), Some(String::new()));
        assert_eq!(extract_wiki_query("参见 [[章节"), Some("章节".into()));
        assert_eq!(extract_wiki_query("[[a]] [["), Some(String::new()));
        assert_eq!(extract_wiki_query("[[a]]"), None);
        assert_eq!(extract_wiki_query("[[a\nb"), None);
        assert_eq!(extract_wiki_query("no bracket"), None);
    }
}
