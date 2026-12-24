//! Keyboard dispatch, text insertion, and deletion commands.

use super::ProseEngine;
use super::selection::{pm_offset_to_text_byte, text_byte_to_pm_offset};
use crate::mv_core::editing::{PairAction, pair_action};
use crate::rich_editor::{
    extensions::link::is_allowed_uri,
    model::{Attrs, Fragment, Mark, Node, utf16_len},
    state::{KeyEvent, Selection, TextSelection, Transaction, TransactionOrigin},
    tables::CellSelection,
};
use serde_json::Value;
use std::sync::LazyLock;

impl ProseEngine {
    /// Dispatch a ProseMirror key event (e.g. `KeyEvent::new("Enter")`, `Shift+Tab`, etc.).
    pub fn handle_key_event(&mut self, event: &KeyEvent) -> bool {
        self.cancel_preedit();
        if event.key == "Enter"
            && !event.ctrl
            && !event.alt
            && !event.meta
            && !event.mod_key
            && self.state.selection().empty()
        {
            let head = self.state.selection().head();
            self.commit_inline_markdown_at(head, Some(head));
        }
        if event.key == "Enter"
            && !event.shift
            && !event.ctrl
            && !event.alt
            && !event.meta
            && !event.mod_key
            && self.try_enter_horizontal_rule()
        {
            return true;
        }
        for plugin in self.state.plugins() {
            let mut produced: Vec<Transaction> = Vec::new();
            let handled = plugin.handle_key_down(&self.state, event, &mut |tr| {
                produced.push(tr);
            });
            if !produced.is_empty() {
                for tr in produced {
                    self.apply(tr);
                }
                return true;
            }
            if handled {
                return true;
            }
        }
        false
    }

    /// Convert a paragraph containing only a thematic-break marker (`---`, `___`,
    /// `***`, `—-`, or 3+ repeated `-`/`_`/`*`) into a `horizontalRule` followed
    /// by a fresh paragraph when the user presses Enter.
    fn try_enter_horizontal_rule(&mut self) -> bool {
        let sel = self.state.selection();
        if !sel.empty() {
            return false;
        }
        let head = sel.head();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };
        if rpos.depth < 1 || rpos.parent().ty().name() != "paragraph" || head < rpos.end(rpos.depth)
        {
            return false;
        }
        // text_content() omits inline atoms, which the block replacement
        // would otherwise silently delete along with the dashes.
        if !rpos.parent().content().iter().all(Node::is_text) {
            return false;
        }
        let text = rpos.parent().text_content();
        let trimmed = text.trim();
        let is_rule = trimmed == "\u{2014}-"
            || (trimmed.len() >= 3
                && (trimmed.bytes().all(|b| b == b'-')
                    || trimmed.bytes().all(|b| b == b'_')
                    || trimmed.bytes().all(|b| b == b'*')));
        if !is_rule {
            return false;
        }
        let schema = self.state.schema();
        let (Some(hr_ty), Some(para_ty)) = (
            schema.node_type("horizontalRule"),
            schema.node_type("paragraph"),
        ) else {
            return false;
        };
        let parent_depth = rpos.depth - 1;
        let idx = rpos.index(parent_depth);
        if !rpos
            .node(parent_depth)
            .can_replace_with(idx, idx + 1, &hr_ty, None)
        {
            return false;
        }
        let (Ok(hr), Ok(para)) = (
            hr_ty.create(None, Fragment::empty(), vec![]),
            para_ty.create(None, Fragment::empty(), vec![]),
        ) else {
            return false;
        };
        let from = rpos.before(rpos.depth);
        let to = rpos.after(rpos.depth);
        let hr_size = hr.node_size();
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Input);
        if tr
            .replace_with(from, to, Fragment::from(vec![hr, para]))
            .is_err()
        {
            return false;
        }
        let caret = (from + hr_size + 1).min(tr.doc().content().size());
        tr.set_selection(TextSelection::create(tr.doc(), caret, None));
        self.apply(tr)
    }

    /// Convenience key dispatcher parsing strings like `"Enter"`, `"Tab"`, `"Shift-Tab"`, `"Backspace"`.
    pub fn handle_key(&mut self, spec: &str) -> bool {
        let mut event = KeyEvent::default();
        let parts: Vec<&str> = spec.split('-').collect();
        for &part in &parts[..parts.len().saturating_sub(1)] {
            match part {
                "Shift" => event.shift = true,
                "Mod" => event.mod_key = true,
                "Ctrl" => event.ctrl = true,
                "Alt" => event.alt = true,
                "Meta" => event.meta = true,
                _ => {}
            }
        }
        event.key = parts.last().copied().unwrap_or(spec).to_owned();
        self.handle_key_event(&event)
    }

    /// Insert typed text, firing ProseMirror InputRules (`# `, `- `, `[ ] `, `**x**`, `` `x` ``, `---`, typography...)
    /// and smart selection auto-wrap (`*`, `` ` ``, `~`, `=`).
    pub fn insert_text(&mut self, text: &str) -> bool {
        self.insert_text_with_pairs(text, true)
    }

    pub(crate) fn insert_text_with_pairs(&mut self, text: &str, auto_pairs: bool) -> bool {
        if text.is_empty() {
            return false;
        }
        self.cancel_preedit();
        if self.last_op_was_delete {
            self.close_history();
            self.last_op_was_delete = false;
        }
        let sel = self.state.selection();
        let (from, to) = (sel.from(), sel.to());

        // Smart auto-wrap on non-empty text selection
        if auto_pairs && from < to && !self.in_code_block() {
            match text {
                "*" => return self.run_command("toggleItalic", Value::Null),
                "`" => return self.run_command("toggleCode", Value::Null),
                "~" => return self.run_command("toggleStrike", Value::Null),
                "=" => return self.run_command("toggleHighlight", Value::Null),
                _ => {}
            }
        }

        let mut skip_closer = false;
        let mut consume_trailing_closer = false;
        let after_text = if sel.empty() && !self.in_code_block() {
            sel.resolved_from()
                .node_after()
                .and_then(|n| n.text().map(str::to_owned))
        } else {
            None
        };
        if auto_pairs {
            let action = pair_action(text, !sel.empty(), || {
                let pos = sel.resolved_from();
                let before = pos
                    .node_before()
                    .and_then(|n| n.text()?.chars().next_back());
                let after = after_text.as_deref().and_then(|s| s.chars().next());
                (before, after)
            });
            match action {
                // Give inline-code, link, image, and task-list input rules a chance
                // to consume both delimiters before simply moving past the closer.
                Some(PairAction::Skip) if matches!(text, "`" | ")" | "]") => skip_closer = true,
                Some(PairAction::Skip) => return self.set_text_selection(from + 1, from + 1),
                Some(PairAction::Wrap(close)) => {
                    // Do not replace a structural selection (e.g. a table)
                    // with a pair of delimiters. Preserve marks and direction
                    // by inserting only at the two edges in one transaction.
                    let (anchor, head) = if sel.is_all() {
                        let start = Selection::at_start(self.doc());
                        let end = Selection::at_end(self.doc());
                        if !start.empty() || !end.empty() {
                            return false;
                        }
                        (start.head(), end.head())
                    } else if sel.resolved_from().parent().is_textblock()
                        && sel.resolved_to().parent().is_textblock()
                    {
                        (sel.anchor(), sel.head())
                    } else {
                        return false;
                    };
                    let (from, to) = (anchor.min(head), anchor.max(head));
                    let mut tr = self.state.tr();
                    tr.set_origin(TransactionOrigin::Input);
                    tr.insert_text(close, Some(to), Some(to));
                    tr.insert_text(text, Some(from), Some(from));
                    if tr.doc().content().size() != self.doc().content().size() + 2 {
                        return false;
                    }
                    tr.set_selection(TextSelection::create(tr.doc(), anchor + 1, Some(head + 1)));
                    let applied = self.apply(tr);
                    if applied {
                        self.record_pending_inline_md(from, to + 2);
                    }
                    return applied;
                }
                None => {}
            }
        }
        // Also let IME commits (`auto_pairs == false`) and pre-paired symmetric
        // delimiters (`**dsf|**` + `*` + `*`) consume a matching closer immediately
        // after the caret when an InputRule matches.
        if !skip_closer
            && sel.empty()
            && !self.in_code_block()
            && let Some(last) = text.chars().last()
            && matches!(last, '`' | ')' | ']' | '*' | '_' | '~' | '=' | '$')
            && after_text.as_deref().is_some_and(|s| s.starts_with(last))
        {
            consume_trailing_closer = true;
        }

        // Let plugins' InputRules intercept first!
        let rule_to = to + usize::from(skip_closer || consume_trailing_closer);
        for plugin in self.state.plugins() {
            let mut produced: Vec<Transaction> = Vec::new();
            let handled = plugin.handle_text_input(&self.state, from, rule_to, text, &mut |tr| {
                produced.push(tr);
            });
            if !produced.is_empty() {
                for tr in produced {
                    self.apply(tr);
                }
                self.close_history();
                return true;
            }
            if handled {
                return true;
            }
        }

        if skip_closer {
            let moved = self.set_text_selection(rule_to, rule_to);
            self.commit_inline_markdown_at(from, Some(rule_to));
            return moved;
        }
        // When typing the first char of a symmetric double closer right before
        // pre-paired delimiters (e.g. `**dsf|**` + `*`), step over the first
        // closer so the second char triggers `consume_trailing_closer` + InputRule.
        if from == to
            && !self.in_code_block()
            && text.len() == 1
            && let Some(ch) = text.chars().next()
            && matches!(ch, '*' | '_' | '~' | '=')
            && let Some(after) = after_text.as_deref()
            && let double = [ch, ch].into_iter().collect::<String>()
            && after.starts_with(&double)
            && let Ok(rp) = self.state.doc().resolve(from)
            && rp.parent().is_textblock()
            && !rp.parent().ty().spec().code
            && rp
                .parent()
                .content()
                .text_between(0, rp.parent_offset, None, Some("\u{fffc}"))
                .contains(&double)
        {
            return self.set_text_selection(from + 1, from + 1);
        }
        // Multi-character commits (e.g. IME committing "## 标题" or " 标题"
        // right after "#") may contain a block shortcut followed by text.
        // Split at the whitespace ending the shortcut so InputRules fire.
        if !self.in_code_block()
            && from == to
            && text.chars().count() > 1
            && !text.contains('\n')
            && let Ok(rp) = self.state.doc().resolve(from)
            && rp.parent().is_textblock()
            && !rp.parent().ty().spec().code
        {
            let before =
                rp.parent()
                    .content()
                    .text_between(0, rp.parent_offset, None, Some("\u{fffc}"));
            let combined = format!("{before}{text}");
            if let Some(split_end) = block_prefix_split_offset(&before, &combined) {
                let (head, tail) = text.split_at(split_end);
                self.insert_text_with_pairs(head, false);
                if !tail.is_empty() {
                    self.insert_text_with_pairs(tail, false);
                }
                return true;
            }
        }
        if self.is_cross_cell_text_selection() {
            return self.delete_cross_cell_text_selection(Some(text));
        }

        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Input);
        tr.insert_text(text, None, None);
        let applied = self.apply(tr);
        if applied && !self.in_code_block() {
            let after_head = self.state.selection().head();
            self.record_pending_inline_md(from.min(after_head), after_head);
            self.commit_inline_markdown_at(after_head, Some(after_head));
        }
        applied
    }
    /// Delete the current selection (for cut).
    pub fn delete_selection(&mut self) -> bool {
        self.cancel_preedit();
        if self.is_cross_cell_text_selection() {
            return self.delete_cross_cell_text_selection(None);
        }
        if self
            .state
            .selection()
            .as_custom::<CellSelection>()
            .is_some()
        {
            let cmd = crate::rich_editor::tables::delete_cell_selection();
            let mut produced: Option<Transaction> = None;
            if cmd(&self.state, Some(&mut |tr| produced = Some(tr)))
                && let Some(tr) = produced
            {
                return self.apply(tr);
            }
            return false;
        }
        if self.state.selection().empty() {
            return false;
        }
        let mut tr = self.state.tr();
        tr.delete_selection();
        self.apply(tr)
    }

    /// Outdent the current line in a paragraph or code block by removing up to
    /// `max_spaces` leading spaces (or a single leading `\t`).
    pub fn outdent_line(&mut self, max_spaces: usize) -> bool {
        self.cancel_preedit();
        let sel = self.state.selection();
        if !sel.empty() {
            return false;
        }
        let head = sel.head();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };
        if !rpos.parent().inline_content() {
            return false;
        }
        let parent = rpos.parent();
        let block_start = rpos.start(rpos.depth);
        let text = parent.text_content();
        let head_byte = pm_offset_to_text_byte(parent, rpos.parent_offset).min(text.len());
        let line_start_byte = text[..head_byte].rfind('\n').map_or(0, |i| i + 1);
        let line_rest = &text[line_start_byte..];
        let remove_chars = if line_rest.starts_with('\t') {
            1
        } else {
            line_rest
                .chars()
                .take(max_spaces)
                .take_while(|&c| c == ' ')
                .count()
        };
        if remove_chars == 0 {
            return false;
        }
        let from = block_start + text_byte_to_pm_offset(parent, line_start_byte);
        let to = block_start + text_byte_to_pm_offset(parent, line_start_byte + remove_chars);
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Input);
        if tr.delete(from, to).is_ok() {
            return self.apply(tr);
        }
        false
    }

    /// Backspace handler matching NSH's `RichEditor` controller:
    /// 1. Delete an immediately preceding standalone image block (or inline image atom)
    ///    so pressing Backspace on the line right below an image removes it cleanly instead
    ///    of skipping over it.
    /// 2. Run ProseMirror plugins & base keymap (selection delete, join_backward,
    ///    exit empty heading/list/blockquote/codeBlock, clear table cell selection).
    /// 3. If unhandled inside a textblock (`parent_offset > 0`), delete one full
    ///    Unicode grapheme cluster backward (ProseMirror leaves intra-textblock
    ///    character deletion to the host view).
    pub fn delete_backward(&mut self) -> bool {
        self.cancel_preedit();
        if !self.last_op_was_delete {
            self.close_history();
            self.last_op_was_delete = true;
        }
        // Guard block-start Backspace BEFORE image deletion and ProseMirror's `join_backward`:
        // 1. If a `horizontalRule` sits immediately before the start of the current
        //    block (even a heading), Backspace removes the horizontal rule directly
        //    without stripping the heading format first.
        // 2. Otherwise at the start of a heading, peel heading -> paragraph first
        //    instead of touching whatever block (image, codeBlock, etc.) sits above it.
        // 3. Never merge prose into a preceding codeBlock / raw HTML / YAML / Math block.
        if self.state.selection().empty() {
            let head = self.state.selection().head();
            if let Ok(rpos) = self.state.doc().resolve(head)
                && rpos.parent().inline_content()
                && head <= rpos.start(rpos.depth)
            {
                if rpos.depth >= 1 && rpos.index(rpos.depth - 1) > 0 {
                    let container = rpos.node(rpos.depth - 1);
                    let prev_sibling = container.child(rpos.index(rpos.depth - 1) - 1);
                    if prev_sibling.ty().name() == "horizontalRule" {
                        let hr_to = rpos.before(rpos.depth);
                        let hr_from = hr_to.saturating_sub(prev_sibling.node_size());
                        let mut tr = self.state.tr();
                        tr.set_origin(TransactionOrigin::Input);
                        if tr.delete(hr_from, hr_to).is_ok() {
                            return self.apply(tr);
                        }
                    }
                }
                let parent_name = rpos.parent().ty().name();
                if parent_name == "heading" {
                    return self.run_command("setParagraph", Value::Null);
                }
                if rpos.depth == 1 && rpos.index(0) > 0 {
                    let prev_sibling = self.state.doc().child(rpos.index(0) - 1);
                    if prev_sibling.ty().name() == "codeBlock" {
                        if rpos.parent().content().size() == 0 {
                            let block_from = rpos.before(1);
                            let block_to = rpos.after(1);
                            let mut tr = self.state.tr();
                            tr.set_origin(TransactionOrigin::Input);
                            if tr.delete(block_from, block_to).is_ok() {
                                return self.apply(tr);
                            }
                        }
                        return false;
                    }
                }
            }
        }
        if self.is_cross_cell_text_selection() {
            return self.delete_cross_cell_text_selection(None);
        }
        if self.state.selection().empty() && self.try_delete_adjacent_image(false) {
            return true;
        }
        if self.handle_key("Backspace") {
            return true;
        }
        let sel = self.state.selection();
        if !sel.empty() {
            return self.delete_selection();
        }
        let head = sel.head();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };
        if !rpos.parent().inline_content() {
            return false;
        }
        let block_start = rpos.start(rpos.depth);
        if head <= block_start {
            // At start of a non-paragraph textblock (e.g. heading/codeBlock): convert to paragraph
            let name = rpos.parent().ty().name();
            if name == "heading" || name == "codeBlock" {
                return self.run_command("setParagraph", Value::Null);
            }
            return false;
        }
        let prev = self.prev_caret_pos(head).max(block_start);
        if prev >= head {
            return false;
        }
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Input);
        if tr.delete(prev, head).is_err() {
            return false;
        }
        self.apply(tr)
    }

    /// Forward Delete handler matching NSH's `RichEditor` controller:
    /// 1. Delete an immediately following standalone image block (or inline image atom).
    /// 2. Run ProseMirror plugins & base keymap (selection delete, join_forward, etc.).
    /// 3. If unhandled inside a textblock (`head < block_end`), delete one full
    ///    Unicode grapheme cluster forward.
    pub fn delete_forward(&mut self) -> bool {
        self.cancel_preedit();
        if !self.last_op_was_delete {
            self.close_history();
            self.last_op_was_delete = true;
        }
        if self.is_cross_cell_text_selection() {
            return self.delete_cross_cell_text_selection(None);
        }
        if self.state.selection().empty() {
            let head = self.state.selection().head();
            if let Ok(rpos) = self.state.doc().resolve(head)
                && rpos.parent().inline_content()
                && head >= rpos.end(rpos.depth)
                && rpos.depth >= 1
            {
                let container = rpos.node(rpos.depth - 1);
                let next_idx = rpos.index(rpos.depth - 1) + 1;
                if next_idx < container.child_count() {
                    let next_sibling = container.child(next_idx);
                    if next_sibling.ty().name() == "horizontalRule" {
                        let hr_from = rpos.after(rpos.depth);
                        let hr_to = hr_from + next_sibling.node_size();
                        let mut tr = self.state.tr();
                        tr.set_origin(TransactionOrigin::Input);
                        if tr.delete(hr_from, hr_to).is_ok() {
                            return self.apply(tr);
                        }
                    }
                }
            }
        }
        if self.state.selection().empty() && self.try_delete_adjacent_image(true) {
            return true;
        }
        if self.handle_key("Delete") {
            return true;
        }
        let sel = self.state.selection();
        if !sel.empty() {
            return self.delete_selection();
        }
        let head = sel.head();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };
        if !rpos.parent().inline_content() {
            return false;
        }
        let block_end = rpos.end(rpos.depth);
        if head >= block_end {
            return false;
        }
        let max = self.state.doc().content().size();
        let next = self.next_caret_pos(head, max).min(block_end);
        if next <= head {
            return false;
        }
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Input);
        if tr.delete(head, next).is_err() {
            return false;
        }
        self.apply(tr)
    }

    pub(super) fn is_standalone_image_block(node: &Node) -> bool {
        node.ty().name() == "image"
            || (node.ty().name() == "paragraph"
                && node.child_count() == 1
                && node.child(0).ty().name() == "image")
    }

    /// If the collapsed caret sits directly after (`forward == false`) or directly before
    /// (`forward == true`) a standalone image block, return that block's position so the
    /// UI can select it on the first Backspace/Delete press before deleting on the second.
    pub fn adjacent_image_block(&self, forward: bool) -> Option<usize> {
        let sel = self.state.selection();
        if !sel.empty() {
            return None;
        }
        let head = sel.head();
        let rpos = self.state.doc().resolve(head).ok()?;

        // Inside a standalone image paragraph directly beside the image atom
        if rpos.depth >= 1 && Self::is_standalone_image_block(rpos.parent()) {
            let beside = if forward {
                rpos.node_after()
            } else {
                rpos.node_before()
            };
            if beside.is_some_and(|n| n.ty().name() == "image") {
                return Some(rpos.before(rpos.depth));
            }
        }

        if rpos.depth < 1 || !rpos.parent().inline_content() {
            return None;
        }
        let parent_depth = rpos.depth - 1;
        let container = rpos.node(parent_depth);
        let child_index = rpos.index(parent_depth);

        if !forward
            && head == rpos.start(rpos.depth)
            && child_index > 0
            && rpos.depth == 1
            && rpos.parent().ty().name() == "paragraph"
        {
            let prev = container.child(child_index - 1);
            if Self::is_standalone_image_block(prev) {
                return Some(rpos.before(rpos.depth).saturating_sub(prev.node_size()));
            }
        } else if forward
            && head == rpos.end(rpos.depth)
            && child_index + 1 < container.child_count()
        {
            let next = container.child(child_index + 1);
            if Self::is_standalone_image_block(next) {
                return Some(rpos.after(rpos.depth));
            }
        }
        None
    }

    /// Delete an adjacent inline image atom or standalone image block before (`forward == false`)
    /// or after (`forward == true`) the collapsed caret in one undoable transaction.
    fn try_delete_adjacent_image(&mut self, forward: bool) -> bool {
        let head = self.state.selection().head();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };

        // Case 1: Inline image atom directly beside the caret inside the same textblock
        if forward {
            if let Some(after_node) = rpos.node_after()
                && after_node.ty().name() == "image"
            {
                if rpos.depth >= 1 && Self::is_standalone_image_block(rpos.parent()) {
                    return self.delete_block_at(rpos.before(rpos.depth));
                }
                let mut tr = self.state.tr();
                tr.set_origin(TransactionOrigin::Input);
                if tr.delete(head, head + after_node.node_size()).is_ok() {
                    return self.apply(tr);
                }
            }
        } else if let Some(before_node) = rpos.node_before()
            && before_node.ty().name() == "image"
        {
            if rpos.depth >= 1 && Self::is_standalone_image_block(rpos.parent()) {
                return self.delete_block_at(rpos.before(rpos.depth));
            }
            let mut tr = self.state.tr();
            tr.set_origin(TransactionOrigin::Input);
            if tr.delete(head - before_node.node_size(), head).is_ok() {
                return self.apply(tr);
            }
        }

        // Case 2: Caret at the very start/end of a textblock adjacent to a standalone image block
        if rpos.depth < 1 || !rpos.parent().inline_content() {
            return false;
        }
        let parent_depth = rpos.depth - 1;
        let container = rpos.node(parent_depth);
        let child_index = rpos.index(parent_depth);

        if !forward
            && head == rpos.start(rpos.depth)
            && child_index > 0
            && rpos.depth == 1
            && rpos.parent().ty().name() == "paragraph"
        {
            let prev = container.child(child_index - 1);
            if Self::is_standalone_image_block(prev) {
                let block_end = rpos.before(rpos.depth);
                let block_start = block_end.saturating_sub(prev.node_size());
                let mut tr = self.state.tr();
                tr.set_origin(TransactionOrigin::Input);
                if tr.delete(block_start, block_end).is_ok() {
                    let target = (block_start + 1).min(tr.doc().content().size());
                    if let Ok(r) = tr.doc().resolve(target) {
                        tr.set_selection(Selection::near(&r, 1));
                    }
                    return self.apply(tr);
                }
            }
        } else if forward
            && head == rpos.end(rpos.depth)
            && child_index + 1 < container.child_count()
        {
            let next = container.child(child_index + 1);
            if Self::is_standalone_image_block(next) {
                let block_start = rpos.after(rpos.depth);
                let block_end = block_start + next.node_size();
                let mut tr = self.state.tr();
                tr.set_origin(TransactionOrigin::Input);
                if tr.delete(block_start, block_end).is_ok() {
                    return self.apply(tr);
                }
            }
        }

        false
    }
    /// Delete one word backward or forward (for Ctrl+Backspace / Ctrl+Delete).
    pub fn delete_word(&mut self, forward: bool) -> bool {
        if !self.state.selection().empty() {
            return self.delete_selection();
        }
        let from = self.state.selection().head();
        self.word_move(forward, true);
        if self.state.selection().empty() || self.state.selection().head() == from {
            return self.handle_key(if forward { "Delete" } else { "Backspace" });
        }
        self.delete_selection()
    }
    /// Delete from the caret to the start (`forward = false`) or end (`forward = true`) of the
    /// current line/textblock in one undoable transaction.
    ///
    /// Inside a code block, stops at the nearest `\n` line boundary instead of clearing the whole
    /// fence. If the caret is already at the line edge, delegates to backward/forward delete.
    pub fn delete_to_line_edge(&mut self, forward: bool) -> bool {
        self.cancel_preedit();
        let sel = self.state.selection();
        if !sel.empty() {
            return self.delete_selection();
        }
        let head = sel.head();
        let Ok(rpos) = self.state.doc().resolve(head) else {
            return false;
        };
        let block_start = rpos.start(rpos.depth);
        let block_end = rpos.end(rpos.depth);

        let (del_from, del_to) = if rpos.parent().ty().name() == "codeBlock" {
            let text = rpos.parent().text_content();
            let offset_utf16 = head.saturating_sub(block_start);
            let mut byte_idx = 0usize;
            let mut seen_u16 = 0usize;
            for (b, ch) in text.char_indices() {
                if seen_u16 >= offset_utf16 {
                    byte_idx = b;
                    break;
                }
                seen_u16 += ch.len_utf16();
                byte_idx = b + ch.len_utf8();
            }
            if !forward {
                let line_start_b = text[..byte_idx].rfind('\n').map_or(0, |i| i + 1);
                let line_start_u16: usize = text[..line_start_b].chars().map(char::len_utf16).sum();
                (block_start + line_start_u16, head)
            } else {
                let line_end_b = text[byte_idx..]
                    .find('\n')
                    .map_or(text.len(), |i| byte_idx + i);
                let line_end_u16: usize = text[..line_end_b].chars().map(char::len_utf16).sum();
                (head, block_start + line_end_u16)
            }
        } else if !forward {
            (block_start, head)
        } else {
            (head, block_end)
        };

        if del_from >= del_to {
            return if forward {
                self.delete_forward()
            } else {
                self.delete_backward()
            };
        }

        self.close_history();
        let mut tr = self.state.tr();
        let _ = tr.delete(del_from, del_to);
        if let Ok(r) = tr.doc().resolve(del_from.min(tr.doc().content().size())) {
            tr.set_selection(Selection::near(&r, -1));
        }
        self.apply(tr)
    }
}

fn block_prefix_split_offset(before: &str, combined: &str) -> Option<usize> {
    static BLOCK_PREFIX_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = BLOCK_PREFIX_RE.get_or_init(|| {
        regex::Regex::new(
            r"^(?:#{1,6}\s|>\s|[-+*]\s|\d+\.\s|\[(?:[ xX])?\]\s|```[A-Za-z0-9_+#.-]*\s|~~~[A-Za-z0-9_+#.-]*\s|\$\$\s)",
        )
        .expect("valid block prefix regex")
    });
    let m = re.find(combined)?;
    let split = m.end();
    if split > before.len() && split < combined.len() {
        Some(split - before.len())
    } else {
        None
    }
}

enum InlineMdKind {
    Code,
    Math(String),
    Image {
        src: String,
        alt: String,
        width: Option<u32>,
        title: Option<String>,
    },
    Link {
        label: String,
        href: String,
        title: Option<String>,
    },
    BoldItalic,
    Bold,
    Italic,
    Strike,
    Highlight,
}

struct InlineMdCandidate {
    priority: u8,
    m_start: usize,
    m_end: usize,
    in_start: usize,
    in_end: usize,
    kind: InlineMdKind,
}

struct InlineMdSpan {
    from: usize,
    to: usize,
    inner_from: usize,
    inner_to: usize,
    kind: InlineMdKind,
}

fn prev_char(s: &str, byte_idx: usize) -> Option<char> {
    s[..byte_idx].chars().next_back()
}

fn next_char(s: &str, byte_idx: usize) -> Option<char> {
    s[byte_idx..].chars().next()
}

fn is_ascii_alnum(ch: Option<char>) -> bool {
    ch.is_some_and(|c| c.is_ascii_alphanumeric())
}

fn scan_inline_md_run(run_doc_start: usize, text: &str) -> Vec<InlineMdSpan> {
    static CODE_RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"`([^`\n]+)`").expect("valid code regex"));
    static MATH_RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\$([^$\n]+)\$").expect("valid math regex"));
    static IMAGE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"!\[([^\]\n]*)\]\(([^)\s]+)(?:\s+["']([^"']*)["'])?\)"#)
            .expect("valid image regex")
    });
    static LINK_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"\[([^\]\n]+)\]\(([^)\s]+)(?:\s+["']([^"']*)["'])?\)"#)
            .expect("valid link regex")
    });
    static BOLD_ITALIC_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\*\*\*([^*\s](?:[^*]*[^*\s])?)\*\*\*").expect("valid bold italic regex")
    });
    static BOLD_STAR_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\*\*([^*\s](?:[^*]*[^*\s])?)\*\*").expect("valid bold star regex")
    });
    static BOLD_UNDER_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"__([^_\s](?:[^_]*[^_\s])?)__").expect("valid bold under regex")
    });
    static ITALIC_STAR_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\*([^*\s](?:[^*]*[^*\s])?)\*").expect("valid italic star regex")
    });
    static ITALIC_UNDER_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"_([^_\s](?:[^_]*[^_\s])?)_").expect("valid italic under regex")
    });
    static STRIKE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"~~([^~\s](?:[^~]*[^~\s])?)~~").expect("valid strike regex")
    });
    static HIGHLIGHT_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"==([^=\s](?:[^=]*[^=\s])?)==").expect("valid highlight regex")
    });

    let mut candidates = Vec::new();

    for cap in CODE_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('`' | '\\'))
            || matches!(next_char(text, m.end()), Some('`'))
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 1,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Code,
        });
    }

    for cap in MATH_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        let s = inner.as_str();
        if s.is_empty()
            || s.starts_with(char::is_whitespace)
            || s.ends_with(char::is_whitespace)
            || matches!(prev_char(text, m.start()), Some('$' | '\\'))
            || matches!(next_char(text, m.end()), Some('$'))
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 2,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Math(s.to_owned()),
        });
    }

    for cap in IMAGE_RE.captures_iter(text) {
        let (Some(m), Some(src_m)) = (cap.get(0), cap.get(2)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('\\')) {
            continue;
        }
        let src = src_m.as_str();
        if !is_allowed_uri(src, &[]) {
            continue;
        }
        let raw_alt = cap.get(1).map_or("", |g| g.as_str());
        let (alt, width) = crate::image_size::split_alt_size(raw_alt);
        let title = cap.get(3).map(|g| g.as_str().to_owned());
        candidates.push(InlineMdCandidate {
            priority: 3,
            m_start: m.start(),
            m_end: m.end(),
            in_start: m.start(),
            in_end: m.end(),
            kind: InlineMdKind::Image {
                src: src.to_owned(),
                alt: alt.to_owned(),
                width,
                title,
            },
        });
    }

    for cap in LINK_RE.captures_iter(text) {
        let (Some(m), Some(label_m), Some(href_m)) = (cap.get(0), cap.get(1), cap.get(2)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('!' | '\\')) {
            continue;
        }
        let href = href_m.as_str();
        if !is_allowed_uri(href, &[]) {
            continue;
        }
        let title = cap.get(3).map(|g| g.as_str().to_owned());
        candidates.push(InlineMdCandidate {
            priority: 4,
            m_start: m.start(),
            m_end: m.end(),
            in_start: label_m.start(),
            in_end: label_m.end(),
            kind: InlineMdKind::Link {
                label: label_m.as_str().to_owned(),
                href: href.to_owned(),
                title,
            },
        });
    }

    for cap in BOLD_ITALIC_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('*' | '\\'))
            || matches!(next_char(text, m.end()), Some('*'))
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 5,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::BoldItalic,
        });
    }

    for cap in BOLD_STAR_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('*' | '\\'))
            || matches!(next_char(text, m.end()), Some('*'))
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 6,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Bold,
        });
    }

    for cap in BOLD_UNDER_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        let prev = prev_char(text, m.start());
        let next = next_char(text, m.end());
        if matches!(prev, Some('_' | '\\'))
            || is_ascii_alnum(prev)
            || matches!(next, Some('_'))
            || is_ascii_alnum(next)
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 6,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Bold,
        });
    }

    for cap in ITALIC_STAR_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('*' | '\\'))
            || matches!(next_char(text, m.end()), Some('*'))
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 7,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Italic,
        });
    }

    for cap in ITALIC_UNDER_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        let prev = prev_char(text, m.start());
        let next = next_char(text, m.end());
        if matches!(prev, Some('_' | '\\'))
            || is_ascii_alnum(prev)
            || matches!(next, Some('_'))
            || is_ascii_alnum(next)
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 7,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Italic,
        });
    }

    for cap in STRIKE_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('~' | '\\'))
            || matches!(next_char(text, m.end()), Some('~'))
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 8,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Strike,
        });
    }

    for cap in HIGHLIGHT_RE.captures_iter(text) {
        let (Some(m), Some(inner)) = (cap.get(0), cap.get(1)) else {
            continue;
        };
        if matches!(prev_char(text, m.start()), Some('=' | '\\'))
            || matches!(next_char(text, m.end()), Some('='))
        {
            continue;
        }
        candidates.push(InlineMdCandidate {
            priority: 9,
            m_start: m.start(),
            m_end: m.end(),
            in_start: inner.start(),
            in_end: inner.end(),
            kind: InlineMdKind::Highlight,
        });
    }

    candidates.sort_by_key(|c| (c.m_start, c.priority));

    let mut picked = Vec::new();
    let mut last_end = 0usize;
    let mut byte_cursor = 0usize;
    let mut u16_cursor = run_doc_start;
    for c in candidates {
        if c.m_start < last_end {
            continue;
        }
        let from = u16_cursor + utf16_len(&text[byte_cursor..c.m_start]);
        let inner_from = from + utf16_len(&text[c.m_start..c.in_start]);
        let inner_to = inner_from + utf16_len(&text[c.in_start..c.in_end]);
        let to = inner_to + utf16_len(&text[c.in_end..c.m_end]);
        byte_cursor = c.m_end;
        u16_cursor = to;
        last_end = c.m_end;
        picked.push(InlineMdSpan {
            from,
            to,
            inner_from,
            inner_to,
            kind: c.kind,
        });
    }
    picked
}

fn has_excluding_mark(doc: &Node, from: usize, to: usize, marks: &[Mark]) -> bool {
    let mut excluded = false;
    let end = to.min(doc.content().size());
    if from < end {
        doc.nodes_between(from, end, &mut |node, _, _, _| {
            if node.is_text() {
                excluded |= node.marks().iter().any(|existing| {
                    marks
                        .iter()
                        .any(|mark| existing.ty != mark.ty && existing.ty.excludes(&mark.ty))
                });
            }
            true
        });
    }
    excluded
}

impl ProseEngine {
    pub(super) fn record_pending_inline_md(&mut self, from: usize, to: usize) {
        if self.in_code_block() {
            return;
        }
        let max = self.state.doc().content().size();
        let Ok(rpos) = self.state.doc().resolve(from.min(max)) else {
            return;
        };
        if !rpos.parent().is_textblock() || rpos.parent().ty().spec().code {
            return;
        }
        let block_start = rpos.start(rpos.depth);
        let (lo, hi) = (from.min(to), from.max(to));
        if let Some((old_from, old_to)) = self.pending_inline_md
            && self
                .state
                .doc()
                .resolve(old_from.min(max))
                .is_ok_and(|p| p.parent().is_textblock() && p.start(p.depth) == block_start)
        {
            self.pending_inline_md = Some((old_from.min(lo), old_to.max(hi)));
        } else {
            self.pending_inline_md = Some((lo, hi));
        }
    }

    /// Convert completed inline Markdown spans touched by recent plain-text
    /// input in the textblock containing `block_pos`. Spans strictly containing
    /// `caret` are left raw until the cursor moves to or outside their boundary.
    pub fn commit_inline_markdown_at(&mut self, block_pos: usize, caret: Option<usize>) -> bool {
        let Some((edit_from, edit_to)) = self.pending_inline_md else {
            return false;
        };
        let doc = self.state.doc();
        let max = doc.content().size();
        let Ok(rpos) = doc.resolve(block_pos.min(max)) else {
            return false;
        };
        let parent = rpos.parent();
        if !parent.is_textblock() || parent.ty().spec().code {
            return false;
        }
        let block_start = rpos.start(rpos.depth);
        let block_end = rpos.end(rpos.depth);
        if edit_to < block_start || edit_from > block_end {
            return false;
        }

        // Gather contiguous scannable plain-text runs, breaking at inline atoms
        // and text runs already carrying code/raw/link marks.
        let mut runs: Vec<(usize, String)> = Vec::new();
        let mut pm_off = block_start;
        for i in 0..parent.child_count() {
            let child = parent.child(i);
            let child_size = child.node_size();
            let protected = child
                .marks()
                .iter()
                .any(|m| matches!(m.ty().name(), "code" | "raw" | "link"));
            if let Some(s) = child.text()
                && !protected
            {
                if let Some((run_start, run_text)) = runs.last_mut()
                    && *run_start + utf16_len(run_text) == pm_off
                {
                    run_text.push_str(s);
                } else {
                    runs.push((pm_off, s.to_owned()));
                }
            }
            pm_off += child_size;
        }

        let mut ready = Vec::new();
        let mut has_active_inside = false;
        for (run_start, run_text) in &runs {
            for span in scan_inline_md_run(*run_start, run_text) {
                if !(span.from < edit_to && span.to > edit_from) {
                    continue;
                }
                if caret.is_some_and(|c| span.from < c && c < span.to) {
                    has_active_inside = true;
                    continue;
                }
                ready.push(span);
            }
        }

        if ready.is_empty() {
            if !has_active_inside && caret.is_none_or(|c| c < block_start || c > block_end) {
                self.pending_inline_md = None;
            }
            return false;
        }

        let schema = self.state.schema();
        let parent_ty = parent.ty();
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::Input);
        let mut stored_to_remove = Vec::new();

        for span in ready.into_iter().rev() {
            match span.kind {
                InlineMdKind::Code
                | InlineMdKind::BoldItalic
                | InlineMdKind::Bold
                | InlineMdKind::Italic
                | InlineMdKind::Strike
                | InlineMdKind::Highlight => {
                    let mark_names: &[&str] = match span.kind {
                        InlineMdKind::Code => &["code"],
                        InlineMdKind::BoldItalic => &["bold", "italic"],
                        InlineMdKind::Bold => &["bold"],
                        InlineMdKind::Italic => &["italic"],
                        InlineMdKind::Strike => &["strike"],
                        InlineMdKind::Highlight => &["highlight"],
                        _ => unreachable!(),
                    };
                    let mut marks = Vec::with_capacity(mark_names.len());
                    let mut allowed = true;
                    for &name in mark_names {
                        let Some(ty) = schema.mark_type(name) else {
                            allowed = false;
                            break;
                        };
                        if !parent_ty.allows_mark_type(&ty) {
                            allowed = false;
                            break;
                        }
                        let Ok(mark) = ty.create(None) else {
                            allowed = false;
                            break;
                        };
                        marks.push(mark);
                    }
                    if !allowed || has_excluding_mark(doc, span.inner_from, span.inner_to, &marks) {
                        continue;
                    }
                    if tr.delete(span.inner_to, span.to).is_err() {
                        continue;
                    }
                    if tr.delete(span.from, span.inner_from).is_err() {
                        continue;
                    }
                    let mark_end = span.from + (span.inner_to - span.inner_from);
                    for mark in marks {
                        let ty = mark.ty.clone();
                        if tr.add_mark(span.from, mark_end, mark).is_ok() {
                            stored_to_remove.push(ty);
                        }
                    }
                }
                InlineMdKind::Link { label, href, title } => {
                    let Some(link_ty) = schema.mark_type("link") else {
                        continue;
                    };
                    if !parent_ty.allows_mark_type(&link_ty) {
                        continue;
                    }
                    let mut attrs = Attrs::new();
                    attrs.insert("href".into(), Value::String(href));
                    attrs.insert("title".into(), title.map_or(Value::Null, Value::String));
                    let Ok(mark) = link_ty.create(Some(attrs)) else {
                        continue;
                    };
                    if has_excluding_mark(
                        doc,
                        span.inner_from,
                        span.inner_to,
                        std::slice::from_ref(&mark),
                    ) {
                        continue;
                    }
                    let mut node_marks = doc
                        .resolve(span.inner_from.min(max))
                        .map(|p| p.marks())
                        .unwrap_or_default();
                    node_marks = mark.add_to_set(&node_marks);
                    let node = schema.text(&label, node_marks);
                    if tr.replace_with(span.from, span.to, node.into()).is_ok() {
                        stored_to_remove.push(link_ty);
                    }
                }
                InlineMdKind::Math(inner) => {
                    let Some(raw_ty) = schema.mark_type("raw") else {
                        continue;
                    };
                    if !parent_ty.allows_mark_type(&raw_ty) {
                        continue;
                    }
                    let mut attrs = Attrs::new();
                    attrs.insert("kind".into(), Value::String("math".into()));
                    let Ok(mark) = raw_ty.create(Some(attrs)) else {
                        continue;
                    };
                    let node = schema.text(&format!("${inner}$"), vec![mark]);
                    if tr.replace_with(span.from, span.to, node.into()).is_ok() {
                        stored_to_remove.push(raw_ty);
                    }
                }
                InlineMdKind::Image {
                    src,
                    alt,
                    width,
                    title,
                } => {
                    let Some(img_ty) = schema.node_type("image") else {
                        continue;
                    };
                    let mut attrs = Attrs::new();
                    attrs.insert("src".into(), Value::String(src));
                    attrs.insert("alt".into(), Value::String(alt));
                    attrs.insert("width".into(), width.map_or(Value::Null, Value::from));
                    attrs.insert("title".into(), title.map_or(Value::Null, Value::String));
                    let Ok(img) = img_ty.create(Some(attrs), Fragment::empty(), vec![]) else {
                        continue;
                    };
                    let _ = tr.replace_with(span.from, span.to, img.into());
                }
            }
        }

        if tr.steps.is_empty() {
            return false;
        }
        if let Some(c) = caret {
            let mapped = tr.mapping.map(c, 1).min(tr.doc().content().size());
            tr.set_selection(TextSelection::create(tr.doc(), mapped, None));
        }
        // Must run AFTER `set_selection`, which resets `stored_marks` to `None`.
        for ty in stored_to_remove {
            tr.remove_stored_mark_type(&ty);
        }

        self.close_history();
        let applied = self.apply(tr);
        self.close_history();
        if applied && !has_active_inside {
            self.pending_inline_md = None;
        }
        applied
    }
}
