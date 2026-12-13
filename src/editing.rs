//! Editor command engine, smart Markdown input rules, and UTF-16 IME composition bridge.

use crate::document::{
    Document, Selection, Snapshot, UndoGroup, byte_to_utf16, clamp_to_char_boundary, next_grapheme,
    prev_grapheme, utf16_to_byte, word_left, word_range_at, word_right,
};
use crate::markdown::{CalloutKind, TableAlign, TableCellSpan};
use crate::projection::{LineBlockKind, Projection, ViewMode};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveBlockPolicy {
    pub raw_table: Option<usize>,
    pub raw_code: Option<usize>,
    pub raw_math: Option<usize>,
    pub raw_frontmatter: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatAction {
    Bold,
    Italic,
    Strike,
    Code,
    Highlight,
    Link(String),
    Heading(u8),
    Quote,
    Callout(CalloutKind),
    BulletList,
    OrderedList,
    TaskList,
    HorizontalRule,
    CodeBlock(String),
    MathBlock,
    MermaidBlock,
    Table { rows: usize, cols: usize },
}

#[derive(Clone, Debug)]
struct PreeditStage {
    replace_source_range: Range<usize>,
    text: String,
    selection_utf16: Range<usize>,
}

pub struct Editor {
    pub document: Document,
    projection: Projection,
    mode: ViewMode,
    staged: Option<PreeditStage>,
}

fn current_timestamp_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Editor {
    pub fn new(raw: impl AsRef<str>) -> Self {
        let document = Document::new(raw);
        let projection = Projection::build(document.snapshot(), ViewMode::LivePreview, 0..0);
        Self {
            document,
            projection,
            mode: ViewMode::LivePreview,
            staged: None,
        }
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ViewMode) {
        if self.mode != mode {
            self.cancel_preedit();
            self.mode = mode;
            self.rebuild_projection();
        }
    }

    pub fn is_read_only(&self) -> bool {
        self.mode == ViewMode::Reading
    }

    pub fn snapshot(&self) -> Snapshot {
        self.document.snapshot()
    }

    pub fn projection(&self) -> &Projection {
        &self.projection
    }

    pub fn selection(&self) -> Selection {
        self.document.selection()
    }

    pub fn set_selection(&mut self, sel: Selection) {
        self.cancel_preedit();
        self.document.set_selection(sel);
        self.rebuild_projection();
    }

    pub fn has_preedit(&self) -> bool {
        self.staged.is_some()
    }

    pub fn preedit_text(&self) -> Option<&str> {
        self.staged.as_ref().map(|s| s.text.as_str())
    }

    fn in_code_or_frontmatter(&self, at: usize) -> bool {
        self.projection
            .syntax
            .frontmatter
            .as_ref()
            .is_some_and(|fm| fm.full.contains(&at))
            || self.projection.syntax.code_at(at).is_some()
    }

    /// Returns whether `/` slash menu can open right now (LivePreview only, empty ordinary line,
    /// no selection, no active IME preedit, not inside fenced code or YAML frontmatter).
    pub fn can_open_slash(&self) -> bool {
        if self.mode != ViewMode::LivePreview
            || self.staged.is_some()
            || !self.document.selection().is_empty()
        {
            return false;
        }
        let at = self.document.selection().head;
        if self.in_code_or_frontmatter(at) {
            return false;
        }
        let source = self.document.source();
        let line_range = self.document.line_range_at(at);
        let before = &source[line_range.start..at];
        before == "/"
    }

    pub fn rebuild_projection(&mut self) {
        let sel = self.document.selection().range();
        self.projection = Projection::build(self.document.snapshot(), self.mode, sel);
    }

    pub fn cancel_preedit(&mut self) {
        self.staged = None;
    }

    pub fn insert_text(&mut self, text: &str) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let range = sel.range();

        // Paste URL onto non-empty selection -> [selected](url)
        if !range.is_empty() && self.mode != ViewMode::Source && is_http_url(text.trim()) {
            let selected = &self.document.source()[range.clone()];
            if !selected.contains('\n') {
                let url = text.trim();
                let md = format!("[{selected}]({url})");
                let end = range.start + md.len();
                let _ =
                    self.document
                        .replace(range, &md, Selection::caret(end), UndoGroup::None, ts);
                self.rebuild_projection();
                return true;
            }
        }

        // Smart wrap selection with inline formatting marker in LivePreview
        if !range.is_empty() && self.mode == ViewMode::LivePreview && text.chars().count() == 1 {
            let wrap = match text {
                "*" => Some(("**", "**")),
                "_" => Some(("_", "_")),
                "~" => Some(("~~", "~~")),
                "`" => Some(("`", "`")),
                "=" => Some(("==", "==")),
                _ => None,
            };
            if let Some((open, close)) = wrap {
                let selected = &self.document.source()[range.clone()];
                if !selected.contains('\n') {
                    let md = format!("{open}{selected}{close}");
                    let new_sel = Selection::new(
                        range.start + open.len(),
                        range.start + open.len() + selected.len(),
                    );
                    let _ = self
                        .document
                        .replace(range, &md, new_sel, UndoGroup::None, ts);
                    self.rebuild_projection();
                    return true;
                }
            }
        }

        // Handle Enter smart continuation (lists, tasks, quotes)
        if text == "\n" || text == "\r\n" {
            return self.insert_newline();
        }

        let norm = if text.contains('\r') {
            std::borrow::Cow::Owned(text.replace("\r\n", "\n"))
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let end = range.start + norm.len();
        let _ = self
            .document
            .replace(range, &norm, Selection::caret(end), UndoGroup::Insert, ts);
        self.rebuild_projection();
        true
    }

    pub fn insert_newline(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let range = sel.range();

        if range.is_empty()
            && self.mode != ViewMode::Source
            && !self.in_code_or_frontmatter(range.start)
        {
            let at = range.start;
            let lr = self.document.line_range_at(at);
            let line = self.document.source()[lr.clone()].to_owned();

            if let Some(cont) = compute_line_continuation(&line, at - lr.start) {
                match cont {
                    LineContinuation::ExitPrefix => {
                        // Clear prefix on empty list/quote item
                        let _ = self.document.replace(
                            lr.clone(),
                            "",
                            Selection::caret(lr.start),
                            UndoGroup::None,
                            ts,
                        );
                        self.rebuild_projection();
                        return true;
                    }
                    LineContinuation::Prefix(prefix) => {
                        let ins = format!("\n{prefix}");
                        let new_pos = at + ins.len();
                        let _ = self.document.replace(
                            at..at,
                            &ins,
                            Selection::caret(new_pos),
                            UndoGroup::None,
                            ts,
                        );
                        self.rebuild_projection();
                        return true;
                    }
                }
            }
        }

        let new_pos = range.start + 1;
        let _ = self.document.replace(
            range,
            "\n",
            Selection::caret(new_pos),
            UndoGroup::Insert,
            ts,
        );
        self.rebuild_projection();
        true
    }

    pub fn backspace(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let range = sel.range();
        if !range.is_empty() {
            let pos = range.start;
            let _ = self
                .document
                .replace(range, "", Selection::caret(pos), UndoGroup::Delete, ts);
            self.rebuild_projection();
            return true;
        }

        let at = range.start;
        if at == 0 {
            return false;
        }

        // In LivePreview: backspace right after heading `# ` or list/quote prefix peels structure
        if self.mode != ViewMode::Source && !self.in_code_or_frontmatter(at) {
            let lr = self.document.line_range_at(at);
            let before = &self.document.source()[lr.start..at];
            if let Some(peel_len) = structural_prefix_len_at_cursor(before) {
                let peel_start = lr.start;
                let _ = self.document.replace(
                    peel_start..(peel_start + peel_len),
                    "",
                    Selection::caret(peel_start),
                    UndoGroup::None,
                    ts,
                );
                self.rebuild_projection();
                return true;
            }
        }

        let prev = prev_grapheme(self.document.source(), at);
        let _ = self
            .document
            .replace(prev..at, "", Selection::caret(prev), UndoGroup::Delete, ts);
        self.rebuild_projection();
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let range = sel.range();
        if !range.is_empty() {
            let pos = range.start;
            let _ = self
                .document
                .replace(range, "", Selection::caret(pos), UndoGroup::Delete, ts);
            self.rebuild_projection();
            return true;
        }
        let at = range.start;
        if at >= self.document.source().len() {
            return false;
        }
        let next = next_grapheme(self.document.source(), at);
        let _ = self
            .document
            .replace(at..next, "", Selection::caret(at), UndoGroup::Delete, ts);
        self.rebuild_projection();
        true
    }

    pub fn delete_word_left(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        if !sel.is_empty() {
            return self.backspace();
        }
        let at = sel.head;
        let prev = word_left(self.document.source(), at);
        if prev == at {
            return false;
        }
        let _ = self
            .document
            .replace(prev..at, "", Selection::caret(prev), UndoGroup::Delete, ts);
        self.rebuild_projection();
        true
    }

    pub fn delete_word_right(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        if !sel.is_empty() {
            return self.delete_forward();
        }
        let at = sel.head;
        let next = word_right(self.document.source(), at);
        if next == at {
            return false;
        }
        let _ = self
            .document
            .replace(at..next, "", Selection::caret(at), UndoGroup::Delete, ts);
        self.rebuild_projection();
        true
    }

    pub fn indent_or_tab(&mut self, shift: bool) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let at = self.document.selection().head;
        let lr = self.document.line_range_at(at);
        let line = self.document.source()[lr.clone()].to_owned();

        // Check if inside a list item line
        let trimmed = line.trim_start();
        let is_list = trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("+ ")
            || parse_ordered_prefix(trimmed).is_some();

        if is_list {
            if shift {
                let remove_n = if line.starts_with("  ") {
                    2
                } else if line.starts_with('\t') || line.starts_with(' ') {
                    1
                } else {
                    0
                };
                if remove_n > 0 {
                    let new_head = at.saturating_sub(remove_n).max(lr.start);
                    let _ = self.document.replace(
                        lr.start..(lr.start + remove_n),
                        "",
                        Selection::caret(new_head),
                        UndoGroup::None,
                        ts,
                    );
                    self.rebuild_projection();
                    return true;
                }
                return false;
            } else {
                let _ = self.document.replace(
                    lr.start..lr.start,
                    "  ",
                    Selection::caret(at + 2),
                    UndoGroup::None,
                    ts,
                );
                self.rebuild_projection();
                return true;
            }
        }

        if shift && self.in_code_or_frontmatter(at) {
            let remove_n = if line.starts_with("  ") {
                2
            } else if line.starts_with('\t') || line.starts_with(' ') {
                1
            } else {
                0
            };
            if remove_n > 0 {
                let new_head = at.saturating_sub(remove_n).max(lr.start);
                let _ = self.document.replace(
                    lr.start..(lr.start + remove_n),
                    "",
                    Selection::caret(new_head),
                    UndoGroup::None,
                    ts,
                );
                self.rebuild_projection();
                return true;
            }
            return false;
        }

        if !shift {
            return self.insert_text("  ");
        }
        false
    }

    pub fn move_left(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let new_head = if !extend && !sel.is_empty() {
            sel.range().start
        } else {
            let vis = self.projection.source_to_visible(sel.head);
            let prev_vis = prev_grapheme(&self.projection.visible_text, vis);
            self.projection.visible_to_source(prev_vis)
        };
        let next_sel = if extend {
            Selection::new(sel.anchor, new_head)
        } else {
            Selection::caret(new_head)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_right(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let new_head = if !extend && !sel.is_empty() {
            sel.range().end
        } else {
            let vis = self.projection.source_to_visible(sel.head);
            let next_vis = next_grapheme(&self.projection.visible_text, vis);
            self.projection.visible_to_source(next_vis)
        };
        let next_sel = if extend {
            Selection::new(sel.anchor, new_head)
        } else {
            Selection::caret(new_head)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_word_left(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let new_head = word_left(self.document.source(), sel.head);
        let next_sel = if extend {
            Selection::new(sel.anchor, new_head)
        } else {
            Selection::caret(new_head)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_word_right(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let new_head = word_right(self.document.source(), sel.head);
        let next_sel = if extend {
            Selection::new(sel.anchor, new_head)
        } else {
            Selection::caret(new_head)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_line_home(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let lr = self.document.line_range_at(sel.head);
        let next_sel = if extend {
            Selection::new(sel.anchor, lr.start)
        } else {
            Selection::caret(lr.start)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_line_end(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let lr = self.document.line_range_at(sel.head);
        let next_sel = if extend {
            Selection::new(sel.anchor, lr.end)
        } else {
            Selection::caret(lr.end)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_doc_start(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let next_sel = if extend {
            Selection::new(sel.anchor, 0)
        } else {
            Selection::caret(0)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_doc_end(&mut self, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let end = self.document.source().len();
        let next_sel = if extend {
            Selection::new(sel.anchor, end)
        } else {
            Selection::caret(end)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn move_up_down(&mut self, down: bool, extend: bool) {
        self.cancel_preedit();
        let sel = self.document.selection();
        let source = self.document.source();
        let lr = self.document.line_range_at(sel.head);
        let col_chars = source[lr.start..sel.head].chars().count();

        let new_head = if down {
            if lr.end >= source.len() {
                source.len()
            } else {
                let next_lr = self.document.line_range_at(lr.end + 1);
                nth_char_byte(source, next_lr.clone(), col_chars)
            }
        } else if lr.start == 0 {
            0
        } else {
            let prev_lr = self.document.line_range_at(lr.start - 1);
            nth_char_byte(source, prev_lr, col_chars)
        };

        let next_sel = if extend {
            Selection::new(sel.anchor, new_head)
        } else {
            Selection::caret(new_head)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
    }

    pub fn select_all(&mut self) {
        self.cancel_preedit();
        self.document
            .set_selection(Selection::new(0, self.document.source().len()));
        self.rebuild_projection();
    }

    pub fn select_word_at(&mut self, source_offset: usize) {
        self.cancel_preedit();
        let r = word_range_at(self.document.source(), source_offset);
        self.document.set_selection(Selection::new(r.start, r.end));
        self.rebuild_projection();
    }

    pub fn selected_text(&self) -> String {
        let r = self.document.selection().range();
        self.document.source()[r].to_owned()
    }

    pub fn undo(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ok = self.document.undo();
        if ok {
            self.rebuild_projection();
        }
        ok
    }

    pub fn redo(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ok = self.document.redo();
        if ok {
            self.rebuild_projection();
        }
        ok
    }

    /// Toggle task checkbox `[ ]` <-> `[x]` in source as a single undoable step.
    pub fn toggle_task_checkbox(&mut self, checkbox_range: Range<usize>) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let source = self.document.source();
        if checkbox_range.len() != 3 {
            return false;
        }
        let Some(cur) = source.get(checkbox_range.clone()) else {
            return false;
        };
        let next = match cur {
            "[ ]" => "[x]",
            "[x]" | "[X]" => "[ ]",
            _ => return false,
        };
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let _ = self
            .document
            .replace(checkbox_range, next, sel, UndoGroup::None, ts);
        self.rebuild_projection();
        true
    }

    /// Apply formatting or insert block structure.
    /// When `slash_trigger_range` is `Some(r)`, removing the `/query` trigger and
    /// inserting the formatted content happens as a single undoable transaction.
    pub fn apply_format(&mut self, action: FormatAction, clear_slash_trigger: bool) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let slash_strip_range = if clear_slash_trigger {
            self.detect_slash_trigger_range()
        } else {
            None
        };
        self.apply_format_with_strip(action, slash_strip_range)
    }

    /// Detect `/query` range on the current line up to caret when invoked from slash menu.
    pub fn detect_slash_trigger_range(&self) -> Option<Range<usize>> {
        if self.mode != ViewMode::LivePreview || !self.document.selection().is_empty() {
            return None;
        }
        let at = self.document.selection().head;
        let lr = self.document.line_range_at(at);
        let before = &self.document.source()[lr.start..at];
        if before.starts_with('/') && !before[1..].contains(char::is_whitespace) {
            Some(lr.start..at)
        } else {
            None
        }
    }

    pub fn apply_format_with_strip(
        &mut self,
        action: FormatAction,
        slash_strip: Option<Range<usize>>,
    ) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let range = sel.range();
        let source = self.document.source();

        if let Some(strip) = slash_strip {
            // Single-transaction replacement for slash menu commands
            let lr = self.document.line_range_at(strip.start);
            let after_strip = source[strip.end..lr.end].to_owned();
            let (md, new_sel) = match action {
                FormatAction::Bold => {
                    let md = format!("****{after_strip}");
                    (md, Selection::caret(strip.start + 2))
                }
                FormatAction::Italic => {
                    let md = format!("**{after_strip}");
                    (md, Selection::caret(strip.start + 1))
                }
                FormatAction::Strike => {
                    let md = format!("~~~~{after_strip}");
                    (md, Selection::caret(strip.start + 2))
                }
                FormatAction::Code => {
                    let md = format!("``{after_strip}");
                    (md, Selection::caret(strip.start + 1))
                }
                FormatAction::Highlight => {
                    let md = format!("===={after_strip}");
                    (md, Selection::caret(strip.start + 2))
                }
                FormatAction::Link(url) => {
                    let clean_url = if url.trim().is_empty() {
                        "https://"
                    } else {
                        url.trim()
                    };
                    let label = "链接文本";
                    let md = format!("[{label}]({clean_url}){after_strip}");
                    (
                        md,
                        Selection::new(strip.start + 1, strip.start + 1 + label.len()),
                    )
                }
                FormatAction::Heading(level) => {
                    if level == 0 {
                        (after_strip.clone(), Selection::caret(strip.start))
                    } else {
                        let prefix = format!("{} ", "#".repeat(level.clamp(1, 6) as usize));
                        let caret = strip.start + prefix.len();
                        (format!("{prefix}{after_strip}"), Selection::caret(caret))
                    }
                }
                FormatAction::Quote => {
                    let md = format!("> {after_strip}");
                    (md, Selection::caret(strip.start + 2))
                }
                FormatAction::BulletList => {
                    let md = format!("- {after_strip}");
                    (md, Selection::caret(strip.start + 2))
                }
                FormatAction::OrderedList => {
                    let md = format!("1. {after_strip}");
                    (md, Selection::caret(strip.start + 3))
                }
                FormatAction::TaskList => {
                    let md = format!("- [ ] {after_strip}");
                    (md, Selection::caret(strip.start + 6))
                }
                FormatAction::Callout(kind) => {
                    let body = if after_strip.trim().is_empty() {
                        "在这里填写提示内容。"
                    } else {
                        after_strip.trim()
                    };
                    let md = format!("> [!{}]\n> {body}", kind.label());
                    let caret = strip.start + md.len();
                    (md, Selection::caret(caret))
                }
                FormatAction::HorizontalRule => {
                    let md = "---\n".to_owned();
                    let caret = strip.start + md.len();
                    (md, Selection::caret(caret))
                }
                FormatAction::CodeBlock(lang) => {
                    let md = format!("```{lang}\n\n```");
                    let caret = strip.start + 3 + lang.len() + 1;
                    (md, Selection::caret(caret))
                }
                FormatAction::MathBlock => {
                    let md = "$$\n\\frac{a}{b} = c\n$$".to_owned();
                    let caret = strip.start + 3;
                    (md, Selection::new(caret, caret + 15))
                }
                FormatAction::MermaidBlock => {
                    let md = "```mermaid\ngraph LR\n  A[开始] --> B[完成]\n```".to_owned();
                    let caret = strip.start + "```mermaid\n".len();
                    (md, Selection::caret(caret))
                }
                FormatAction::Table { rows, cols } => {
                    let md = build_table_markdown(rows, cols);
                    (md, Selection::caret(strip.start + 2))
                }
            };
            let _ = self.document.replace(lr, &md, new_sel, UndoGroup::None, ts);
            self.rebuild_projection();
            return true;
        }

        match action {
            FormatAction::Bold => self.toggle_inline_wrap("**", "**"),
            FormatAction::Italic => self.toggle_inline_wrap("*", "*"),
            FormatAction::Strike => self.toggle_inline_wrap("~~", "~~"),
            FormatAction::Code => self.toggle_inline_wrap("`", "`"),
            FormatAction::Highlight => self.toggle_inline_wrap("==", "=="),
            FormatAction::Link(url) => {
                let text = source[range.clone()].to_owned();
                let label = if text.is_empty() {
                    "链接文本"
                } else {
                    &text
                };
                let clean_url = if url.trim().is_empty() {
                    "https://"
                } else {
                    url.trim()
                };
                let md = format!("[{label}]({clean_url})");
                let new_sel = if text.is_empty() {
                    Selection::new(range.start + 1, range.start + 1 + label.len())
                } else {
                    Selection::caret(range.start + md.len())
                };
                let _ = self
                    .document
                    .replace(range, &md, new_sel, UndoGroup::None, ts);
                self.rebuild_projection();
                true
            }
            FormatAction::Heading(level) => self.set_line_heading(level),
            FormatAction::Quote => self.prefix_current_line("> "),
            FormatAction::Callout(kind) => {
                let lr = self.document.line_range_at(range.start);
                let existing = source[lr.clone()].trim().to_owned();
                let body = if existing.is_empty() {
                    "在这里填写提示内容。"
                } else {
                    &existing
                };
                let md = format!("> [!{}]\n> {body}", kind.label());
                let caret = lr.start + md.len();
                let _ =
                    self.document
                        .replace(lr, &md, Selection::caret(caret), UndoGroup::None, ts);
                self.rebuild_projection();
                true
            }
            FormatAction::BulletList => self.prefix_current_line("- "),
            FormatAction::OrderedList => self.prefix_current_line("1. "),
            FormatAction::TaskList => self.prefix_current_line("- [ ] "),
            FormatAction::HorizontalRule => {
                let lr = self.document.line_range_at(range.start);
                let md = if source[lr.clone()].trim().is_empty() {
                    "---\n".to_owned()
                } else {
                    format!("{}\n\n---\n", &source[lr.clone()])
                };
                let caret = lr.start + md.len();
                let _ =
                    self.document
                        .replace(lr, &md, Selection::caret(caret), UndoGroup::None, ts);
                self.rebuild_projection();
                true
            }
            FormatAction::CodeBlock(lang) => {
                let lr = self.document.line_range_at(range.start);
                let content = source[range.clone()].to_owned();
                if !content.is_empty() {
                    let md = format!("```{lang}\n{content}\n```");
                    let caret = range.start + 3 + lang.len() + 1;
                    let _ = self.document.replace(
                        range,
                        &md,
                        Selection::caret(caret),
                        UndoGroup::None,
                        ts,
                    );
                } else if source[lr.clone()].trim().is_empty() {
                    let md = format!("```{lang}\n\n```");
                    let caret = lr.start + 3 + lang.len() + 1;
                    let _ = self.document.replace(
                        lr,
                        &md,
                        Selection::caret(caret),
                        UndoGroup::None,
                        ts,
                    );
                } else {
                    let md = format!("\n\n```{lang}\n\n```");
                    let caret = lr.end + 2 + 3 + lang.len() + 1;
                    let _ = self.document.replace(
                        lr.end..lr.end,
                        &md,
                        Selection::caret(caret),
                        UndoGroup::None,
                        ts,
                    );
                }
                self.rebuild_projection();
                true
            }
            FormatAction::MathBlock => {
                let lr = self.document.line_range_at(range.start);
                let snippet = "$$\n\\frac{a}{b} = c\n$$";
                if source[lr.clone()].trim().is_empty() {
                    let caret = lr.start + 3;
                    let _ = self.document.replace(
                        lr,
                        snippet,
                        Selection::new(caret, caret + 15),
                        UndoGroup::None,
                        ts,
                    );
                } else {
                    let md = format!("\n\n{snippet}");
                    let caret = lr.end + 5;
                    let _ = self.document.replace(
                        lr.end..lr.end,
                        &md,
                        Selection::new(caret, caret + 15),
                        UndoGroup::None,
                        ts,
                    );
                }
                self.rebuild_projection();
                true
            }
            FormatAction::MermaidBlock => {
                let lr = self.document.line_range_at(range.start);
                let snippet = "```mermaid\ngraph LR\n  A[开始] --> B[完成]\n```";
                if source[lr.clone()].trim().is_empty() {
                    let caret = lr.start + "```mermaid\n".len();
                    let _ = self.document.replace(
                        lr,
                        snippet,
                        Selection::caret(caret),
                        UndoGroup::None,
                        ts,
                    );
                } else {
                    let md = format!("\n\n{snippet}");
                    let caret = lr.end + 2 + "```mermaid\n".len();
                    let _ = self.document.replace(
                        lr.end..lr.end,
                        &md,
                        Selection::caret(caret),
                        UndoGroup::None,
                        ts,
                    );
                }
                self.rebuild_projection();
                true
            }
            FormatAction::Table { rows, cols } => {
                let lr = self.document.line_range_at(range.start);
                let table_md = build_table_markdown(rows, cols);
                if source[lr.clone()].trim().is_empty() {
                    let caret = lr.start + 2;
                    let _ = self.document.replace(
                        lr,
                        &table_md,
                        Selection::caret(caret),
                        UndoGroup::None,
                        ts,
                    );
                } else {
                    let md = format!("\n\n{table_md}");
                    let caret = lr.end + 4;
                    let _ = self.document.replace(
                        lr.end..lr.end,
                        &md,
                        Selection::caret(caret),
                        UndoGroup::None,
                        ts,
                    );
                }
                self.rebuild_projection();
                true
            }
        }
    }

    fn toggle_inline_wrap(&mut self, open: &str, close: &str) -> bool {
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let range = sel.range();
        let source = self.document.source();

        let can_unwrap = if open == "*" && close == "*" {
            let stars_before = source[..range.start]
                .bytes()
                .rev()
                .take_while(|&b| b == b'*')
                .count();
            let stars_after = source[range.end..]
                .bytes()
                .take_while(|&b| b == b'*')
                .count();
            stars_before % 2 == 1 && stars_after % 2 == 1
        } else {
            source[..range.start].ends_with(open) && source[range.end..].starts_with(close)
        };

        if can_unwrap {
            let inner = source[range.clone()].to_owned();
            let full = (range.start - open.len())..(range.end + close.len());
            let new_sel = Selection::new(full.start, full.start + inner.len());
            let _ = self
                .document
                .replace(full, &inner, new_sel, UndoGroup::None, ts);
            self.rebuild_projection();
            return true;
        }

        let inner = source[range.clone()].to_owned();
        let wrapped = format!("{open}{inner}{close}");
        let new_sel = if inner.is_empty() {
            Selection::caret(range.start + open.len())
        } else {
            Selection::new(
                range.start + open.len(),
                range.start + open.len() + inner.len(),
            )
        };
        let _ = self
            .document
            .replace(range, &wrapped, new_sel, UndoGroup::None, ts);
        self.rebuild_projection();
        true
    }

    fn set_line_heading(&mut self, level: u8) -> bool {
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let lr = self.document.line_range_at(sel.head);
        let line = self.document.source()[lr.clone()].to_owned();
        let trimmed = line.trim_start();
        let existing_hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        let body = if existing_hashes > 0 && trimmed.as_bytes().get(existing_hashes) == Some(&b' ')
        {
            trimmed[existing_hashes + 1..].to_owned()
        } else {
            line.clone()
        };

        let new_line = if level == 0 {
            body
        } else {
            let prefix = "#".repeat(level.clamp(1, 6) as usize);
            format!("{prefix} {body}")
        };
        let delta = new_line.len() as isize - line.len() as isize;
        let new_head = (sel.head as isize + delta).max(lr.start as isize) as usize;
        let _ = self.document.replace(
            lr,
            &new_line,
            Selection::caret(new_head),
            UndoGroup::None,
            ts,
        );
        self.rebuild_projection();
        true
    }

    fn prefix_current_line(&mut self, prefix: &str) -> bool {
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let lr = self.document.line_range_at(sel.head);
        let line = &self.document.source()[lr.clone()];
        if line.starts_with(prefix) {
            let _ = self.document.replace(
                lr.start..(lr.start + prefix.len()),
                "",
                Selection::caret(sel.head.saturating_sub(prefix.len()).max(lr.start)),
                UndoGroup::None,
                ts,
            );
        } else {
            let _ = self.document.replace(
                lr.start..lr.start,
                prefix,
                Selection::caret(sel.head + prefix.len()),
                UndoGroup::None,
                ts,
            );
        }
        self.rebuild_projection();
        true
    }

    // ---- Table operations (single undoable source transactions) ----

    pub fn table_add_row(&mut self, table_index: usize) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let Some(table) = self.projection.syntax.tables.get(table_index).cloned() else {
            return false;
        };
        let cols = table.header_cells.len().max(1);
        let new_row = format!("\n| {} |", vec![" "; cols].join(" | "));
        let insert_at = table.lines.last().map_or(table.full.end, |r| r.end);
        let ts = current_timestamp_ms();
        let _ = self.document.replace(
            insert_at..insert_at,
            &new_row,
            Selection::caret(insert_at + 3),
            UndoGroup::None,
            ts,
        );
        self.rebuild_projection();
        true
    }

    pub fn table_delete_last_row(&mut self, table_index: usize) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let Some(table) = self.projection.syntax.tables.get(table_index).cloned() else {
            return false;
        };
        if table.lines.len() <= 2 {
            return false;
        }
        let last = table.lines.last().unwrap();
        let del_start = last.start.saturating_sub(1);
        let ts = current_timestamp_ms();
        let _ = self.document.replace(
            del_start..last.end,
            "",
            Selection::caret(del_start),
            UndoGroup::None,
            ts,
        );
        self.rebuild_projection();
        true
    }

    pub fn table_add_column(&mut self, table_index: usize) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let Some(table) = self.projection.syntax.tables.get(table_index).cloned() else {
            return false;
        };
        let mut rebuilt = Vec::new();
        let source = self.document.source();
        for (idx, lr) in table.lines.iter().enumerate() {
            let line = source[lr.clone()].trim_end();
            let base = line.strip_suffix('|').unwrap_or(line).trim_end();
            let suffix = match idx {
                0 => " | 新列 |",
                1 => " | --- |",
                _ => " |  |",
            };
            rebuilt.push(format!("{base}{suffix}"));
        }
        let span_start = table.lines.first().map_or(table.full.start, |r| r.start);
        let span_end = table.lines.last().map_or(table.full.end, |r| r.end);
        let header_new_caret = rebuilt
            .first()
            .map_or(span_start, |hdr| span_start + hdr.len().saturating_sub(2));
        let replacement = rebuilt.join("\n");
        let ts = current_timestamp_ms();
        let _ = self.document.replace(
            span_start..span_end,
            &replacement,
            Selection::caret(header_new_caret),
            UndoGroup::None,
            ts,
        );
        self.rebuild_projection();
        true
    }

    pub fn table_set_alignment(
        &mut self,
        table_index: usize,
        col: usize,
        align: TableAlign,
    ) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let Some(table) = self.projection.syntax.tables.get(table_index).cloned() else {
            return false;
        };
        let Some(delim_line) = table.lines.get(1).cloned() else {
            return false;
        };
        let mut parts: Vec<String> = self.document.source()[delim_line.clone()]
            .trim()
            .trim_matches('|')
            .split('|')
            .map(|s| s.trim().to_owned())
            .collect();
        if col >= parts.len() {
            return false;
        }
        parts[col] = match align {
            TableAlign::None => "---".to_owned(),
            TableAlign::Left => ":---".to_owned(),
            TableAlign::Center => ":---:".to_owned(),
            TableAlign::Right => "---:".to_owned(),
        };
        let new_delim = format!("| {} |", parts.join(" | "));
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let _ = self
            .document
            .replace(delim_line, &new_delim, sel, UndoGroup::None, ts);
        self.rebuild_projection();
        true
    }

    pub fn set_code_language(&mut self, code_index: usize, new_lang: &str) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let Some(code) = self.projection.syntax.codes.get(code_index).cloned() else {
            return false;
        };
        if !code.is_fenced {
            return false;
        }
        let open_line = &self.document.source()[code.opening.clone()];
        let trimmed = open_line.trim_start();
        let indent = &open_line[..open_line.len() - trimmed.len()];
        let fence_chars: String = trimmed
            .chars()
            .take_while(|&c| c == '`' || c == '~')
            .collect();
        let clean_lang = new_lang.replace(['\r', '\n'], "");
        let replacement = format!("{indent}{fence_chars}{}", clean_lang.trim());
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let _ = self
            .document
            .replace(code.opening, &replacement, sel, UndoGroup::None, ts);
        self.rebuild_projection();
        true
    }

    // ---- In-place table cell & live block navigation ----

    pub fn table_cell_at_caret(&self) -> Option<(usize, usize, usize, TableCellSpan)> {
        self.projection
            .syntax
            .table_cell_at(self.document.selection().head)
    }

    fn table_cell_covering_range(
        &self,
        range: &Range<usize>,
    ) -> Option<(usize, usize, usize, TableCellSpan)> {
        let (t_idx, row, col, span) = self.projection.syntax.table_cell_at(range.start)?;
        if range.end <= span.slot.end {
            Some((t_idx, row, col, span))
        } else {
            None
        }
    }

    fn styled_table_cell_at_caret(
        &self,
        policy: LiveBlockPolicy,
    ) -> Option<(usize, usize, usize, TableCellSpan)> {
        if self.mode != ViewMode::LivePreview {
            return None;
        }
        let found = self.table_cell_at_caret()?;
        if policy.raw_table == Some(found.0) {
            None
        } else {
            Some(found)
        }
    }

    pub fn table_ensure_cell(
        &mut self,
        table_index: usize,
        row: usize,
        col: usize,
    ) -> Option<TableCellSpan> {
        let table = self.projection.syntax.tables.get(table_index)?.clone();
        if let Some(span) = table.cell_span(row, col) {
            return Some(span.clone());
        }
        if self.is_read_only() {
            return None;
        }
        let line_idx = if row == 0 { 0 } else { row + 1 };
        let lr = table.lines.get(line_idx)?.clone();
        let existing_cols = if row == 0 {
            table.header_spans.len()
        } else {
            table.body_spans.get(row - 1).map_or(0, Vec::len)
        };
        if col < existing_cols {
            return None;
        }
        let missing = col + 1 - existing_cols;
        let line = self.document.source()[lr.clone()].trim_end();
        let has_trail = line.ends_with('|');
        let base = line.strip_suffix('|').unwrap_or(line).trim_end();
        let mut rebuilt = base.to_owned();
        for _ in 0..missing {
            rebuilt.push_str(" |  ");
        }
        if has_trail || !rebuilt.ends_with('|') {
            rebuilt.push_str(" |");
        }
        let ts = current_timestamp_ms();
        let sel = self.document.selection();
        let _ = self
            .document
            .replace(lr, &rebuilt, sel, UndoGroup::None, ts);
        self.rebuild_projection();
        self.projection
            .syntax
            .tables
            .get(table_index)
            .and_then(|t| t.cell_span(row, col).cloned())
    }

    pub fn table_move_cell(
        &mut self,
        table_index: usize,
        row: usize,
        col: usize,
        select_all: bool,
    ) -> bool {
        self.cancel_preedit();
        let Some(span) = self.table_ensure_cell(table_index, row, col) else {
            return false;
        };
        let next_sel = if select_all && !span.content.is_empty() {
            Selection::new(span.content.start, span.content.end)
        } else {
            Selection::caret(span.content.end)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
        true
    }

    pub fn table_tab(&mut self, shift: bool) -> bool {
        let Some((table_idx, row, col, _)) = self.table_cell_at_caret() else {
            return false;
        };
        let Some(table) = self.projection.syntax.tables.get(table_idx) else {
            return false;
        };
        let rows = table.row_count();
        let cols = table.col_count();
        if shift {
            if col > 0 {
                return self.table_move_cell(table_idx, row, col - 1, true);
            }
            if row > 0 {
                return self.table_move_cell(table_idx, row - 1, cols - 1, true);
            }
            return true;
        }
        if col + 1 < cols {
            return self.table_move_cell(table_idx, row, col + 1, true);
        }
        if row + 1 < rows {
            return self.table_move_cell(table_idx, row + 1, 0, true);
        }
        if self.is_read_only() {
            return true;
        }
        if self.table_add_row(table_idx) {
            return self.table_move_cell(table_idx, rows, 0, false);
        }
        false
    }

    pub fn table_enter(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let Some((table_idx, row, col, _)) = self.table_cell_at_caret() else {
            return false;
        };
        let Some(table) = self.projection.syntax.tables.get(table_idx).cloned() else {
            return false;
        };
        if row + 1 < table.row_count() {
            return self.table_move_cell(table_idx, row + 1, col, false);
        }
        let table_end = table.lines.last().map_or(table.full.end, |l| l.end);
        let source_len = self.document.source().len();
        if table_end >= source_len {
            let ts = current_timestamp_ms();
            let _ = self.document.replace(
                table_end..table_end,
                "\n",
                Selection::caret(table_end + 1),
                UndoGroup::None,
                ts,
            );
            self.rebuild_projection();
        } else {
            self.document.set_selection(Selection::caret(table_end + 1));
            self.rebuild_projection();
        }
        true
    }

    pub fn table_vertical_move(&mut self, down: bool) -> bool {
        self.cancel_preedit();
        let Some((table_idx, row, col, span)) = self.table_cell_at_caret() else {
            return false;
        };
        let Some(table) = self.projection.syntax.tables.get(table_idx).cloned() else {
            return false;
        };
        let source = self.document.source();
        let head = self.document.selection().head;
        let char_col = source[span.content.start.min(head)..head].chars().count();

        if down {
            if row + 1 < table.row_count()
                && let Some(next_span) = self.table_ensure_cell(table_idx, row + 1, col)
            {
                let target =
                    nth_char_byte(self.document.source(), next_span.content.clone(), char_col);
                self.document.set_selection(Selection::caret(target));
                self.rebuild_projection();
                return true;
            }
            let table_end = table.lines.last().map_or(table.full.end, |l| l.end);
            if table_end < self.document.source().len() {
                let next_lr = self.document.line_range_at(table_end + 1);
                let target = nth_char_byte(self.document.source(), next_lr, char_col);
                self.document.set_selection(Selection::caret(target));
                self.rebuild_projection();
            }
            return true;
        }

        if row > 0
            && let Some(prev_span) = self.table_ensure_cell(table_idx, row - 1, col)
        {
            let target = nth_char_byte(self.document.source(), prev_span.content.clone(), char_col);
            self.document.set_selection(Selection::caret(target));
            self.rebuild_projection();
            return true;
        }
        let first_start = table.lines.first().map_or(table.full.start, |l| l.start);
        if first_start > 0 {
            let prev_lr = self.document.line_range_at(first_start - 1);
            let target = nth_char_byte(self.document.source(), prev_lr, char_col);
            self.document.set_selection(Selection::caret(target));
            self.rebuild_projection();
        }
        true
    }

    pub fn table_horizontal_move(&mut self, right: bool, extend: bool) -> bool {
        self.cancel_preedit();
        let Some((table_idx, row, col, span)) = self.table_cell_at_caret() else {
            return false;
        };
        let Some(table) = self.projection.syntax.tables.get(table_idx).cloned() else {
            return false;
        };
        let sel = self.document.selection();
        if extend {
            if right {
                self.move_right(true);
            } else {
                self.move_left(true);
            }
            let next_head = self
                .document
                .selection()
                .head
                .clamp(span.content.start, span.content.end);
            self.document
                .set_selection(Selection::new(sel.anchor, next_head));
            self.rebuild_projection();
            return true;
        }

        if !sel.is_empty() {
            let r = sel.range();
            let target = if right { r.end } else { r.start };
            self.document.set_selection(Selection::caret(target));
            self.rebuild_projection();
            return true;
        }

        let source = self.document.source();
        if right {
            if sel.head < span.content.end {
                let next = next_grapheme(source, sel.head).min(span.content.end);
                self.document.set_selection(Selection::caret(next));
                self.rebuild_projection();
                return true;
            }
            let cols = table.col_count();
            let rows = table.row_count();
            if col + 1 < cols {
                if let Some(next_sp) = self.table_ensure_cell(table_idx, row, col + 1) {
                    self.document
                        .set_selection(Selection::caret(next_sp.content.start));
                    self.rebuild_projection();
                }
            } else if row + 1 < rows {
                if let Some(next_sp) = self.table_ensure_cell(table_idx, row + 1, 0) {
                    self.document
                        .set_selection(Selection::caret(next_sp.content.start));
                    self.rebuild_projection();
                }
            } else {
                let table_end = table.lines.last().map_or(table.full.end, |l| l.end);
                if table_end < source.len() {
                    self.document
                        .set_selection(Selection::caret((table_end + 1).min(source.len())));
                    self.rebuild_projection();
                }
            }
            return true;
        }

        if sel.head > span.content.start {
            let prev = prev_grapheme(source, sel.head).max(span.content.start);
            self.document.set_selection(Selection::caret(prev));
            self.rebuild_projection();
            return true;
        }
        let cols = table.col_count();
        if col > 0 {
            if let Some(prev_sp) = self.table_ensure_cell(table_idx, row, col - 1) {
                self.document
                    .set_selection(Selection::caret(prev_sp.content.end));
                self.rebuild_projection();
            }
        } else if row > 0 {
            if let Some(prev_sp) = self.table_ensure_cell(table_idx, row - 1, cols - 1) {
                self.document
                    .set_selection(Selection::caret(prev_sp.content.end));
                self.rebuild_projection();
            }
        } else {
            let first_start = table.lines.first().map_or(table.full.start, |l| l.start);
            if first_start > 0 {
                self.document
                    .set_selection(Selection::caret(first_start - 1));
                self.rebuild_projection();
            }
        }
        true
    }

    pub fn table_line_home_end(&mut self, end: bool, extend: bool) -> bool {
        self.cancel_preedit();
        let Some((_, _, _, span)) = self.table_cell_at_caret() else {
            return false;
        };
        let target = if end {
            span.content.end
        } else {
            span.content.start
        };
        let sel = self.document.selection();
        let next_sel = if extend {
            Selection::new(sel.anchor, target)
        } else {
            Selection::caret(target)
        };
        self.document.set_selection(next_sel);
        self.rebuild_projection();
        true
    }

    pub fn table_backspace(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let sel = self.document.selection();
        let range = sel.range();
        if !range.is_empty() {
            if self.table_cell_covering_range(&range).is_some() {
                return self.backspace();
            }
            return false;
        }
        let Some((_, _, _, span)) = self.table_cell_at_caret() else {
            return false;
        };
        if sel.head <= span.content.start {
            return false;
        }
        let prev = prev_grapheme(self.document.source(), sel.head).max(span.content.start);
        let ts = current_timestamp_ms();
        let _ = self.document.replace(
            prev..sel.head,
            "",
            Selection::caret(prev),
            UndoGroup::Delete,
            ts,
        );
        self.rebuild_projection();
        true
    }

    pub fn table_delete_forward(&mut self) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let sel = self.document.selection();
        let range = sel.range();
        if !range.is_empty() {
            if self.table_cell_covering_range(&range).is_some() {
                return self.delete_forward();
            }
            return false;
        }
        let Some((_, _, _, span)) = self.table_cell_at_caret() else {
            return false;
        };
        if sel.head >= span.content.end {
            return false;
        }
        let next = next_grapheme(self.document.source(), sel.head).min(span.content.end);
        let ts = current_timestamp_ms();
        let _ = self.document.replace(
            sel.head..next,
            "",
            Selection::caret(sel.head),
            UndoGroup::Delete,
            ts,
        );
        self.rebuild_projection();
        true
    }

    pub fn table_delete_word(&mut self, right: bool) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let sel = self.document.selection();
        let range = sel.range();
        if !range.is_empty() {
            return if right {
                self.table_delete_forward()
            } else {
                self.table_backspace()
            };
        }
        let Some((_, _, _, span)) = self.table_cell_at_caret() else {
            return false;
        };
        let ts = current_timestamp_ms();
        if right {
            if sel.head >= span.content.end {
                return false;
            }
            let next = word_right(self.document.source(), sel.head).min(span.content.end);
            if next <= sel.head {
                return false;
            }
            let _ = self.document.replace(
                sel.head..next,
                "",
                Selection::caret(sel.head),
                UndoGroup::Delete,
                ts,
            );
        } else {
            if sel.head <= span.content.start {
                return false;
            }
            let prev = word_left(self.document.source(), sel.head).max(span.content.start);
            if prev >= sel.head {
                return false;
            }
            let _ = self.document.replace(
                prev..sel.head,
                "",
                Selection::caret(prev),
                UndoGroup::Delete,
                ts,
            );
        }
        self.rebuild_projection();
        true
    }

    pub fn sanitize_table_cell_text(text: &str) -> String {
        let norm = text.replace("\r\n", "\n");
        let mut out = String::with_capacity(norm.len());
        let mut backslashes = 0usize;
        for ch in norm.chars() {
            match ch {
                '\n' | '\r' => {
                    out.push(' ');
                    backslashes = 0;
                }
                '|' => {
                    if backslashes.is_multiple_of(2) {
                        out.push('\\');
                    }
                    out.push('|');
                    backslashes = 0;
                }
                '\\' => {
                    out.push('\\');
                    backslashes += 1;
                }
                other => {
                    out.push(other);
                    backslashes = 0;
                }
            }
        }
        out
    }

    pub fn table_insert_text(&mut self, text: &str) -> bool {
        if self.is_read_only() {
            return false;
        }
        let range = self.document.selection().range();
        if self.table_cell_covering_range(&range).is_none() {
            return false;
        }
        let clean = Self::sanitize_table_cell_text(text);
        self.insert_text(&clean)
    }

    pub fn table_replace_text_in_range_utf16(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        policy: LiveBlockPolicy,
    ) -> bool {
        if self.is_read_only() {
            return false;
        }
        let target_src_range = if let Some(r16) = range_utf16.clone() {
            self.composed_utf16_range_to_source(r16)
        } else if let Some(stage) = &self.staged {
            stage.replace_source_range.clone()
        } else {
            self.document.selection().range()
        };
        let in_styled_cell = self.mode == ViewMode::LivePreview
            && self
                .table_cell_covering_range(&target_src_range)
                .is_some_and(|(idx, _, _, _)| policy.raw_table != Some(idx));
        if in_styled_cell {
            let clean = Self::sanitize_table_cell_text(text);
            self.replace_text_in_range_utf16(range_utf16, &clean)
        } else {
            self.replace_text_in_range_utf16(range_utf16, text)
        }
    }

    pub fn unmark_text_live(&mut self, policy: LiveBlockPolicy) {
        if let Some(stage) = &self.staged
            && self.mode == ViewMode::LivePreview
            && self
                .table_cell_covering_range(&stage.replace_source_range)
                .is_some_and(|(idx, _, _, _)| policy.raw_table != Some(idx))
        {
            let clean = Self::sanitize_table_cell_text(&stage.text);
            let mut stage = self.staged.take().unwrap();
            stage.text = clean;
            self.staged = Some(stage);
        }
        self.unmark_text();
    }

    pub fn table_select_all_cell_or_doc(&mut self, policy: LiveBlockPolicy) -> bool {
        if let Some((_, _, _, span)) = self.styled_table_cell_at_caret(policy)
            && !span.content.is_empty()
            && self.document.selection().range() != span.content
        {
            self.cancel_preedit();
            self.document
                .set_selection(Selection::new(span.content.start, span.content.end));
            self.rebuild_projection();
            return true;
        }
        self.select_all();
        true
    }

    pub fn is_hidden_delimiter_line(
        &self,
        line_range: &Range<usize>,
        policy: LiveBlockPolicy,
    ) -> bool {
        if self.mode != ViewMode::LivePreview {
            return false;
        }
        let source = self.document.source();
        let line = match self
            .projection
            .lines
            .iter()
            .find(|l| l.source_range == *line_range)
        {
            Some(l) => l,
            None => return false,
        };
        match line.block {
            LineBlockKind::CodeLine {
                code_index,
                is_fence_edge: true,
                ..
            } => {
                if policy.raw_code == Some(code_index) {
                    return false;
                }
                self.projection.lines.iter().any(|l| {
                    matches!(
                        l.block,
                        LineBlockKind::CodeLine {
                            code_index: ci,
                            is_fence_edge: false,
                            ..
                        } if ci == code_index
                    )
                })
            }
            LineBlockKind::DisplayMath { math_index, .. } => {
                if policy.raw_math == Some(math_index) {
                    return false;
                }
                let block_lines: Vec<_> = self
                    .projection
                    .lines
                    .iter()
                    .filter(|l| {
                        matches!(
                            l.block,
                            LineBlockKind::DisplayMath { math_index: mi, .. } if mi == math_index
                        )
                    })
                    .collect();
                if block_lines.len() < 2 {
                    return false;
                }
                let has_body = block_lines
                    .iter()
                    .any(|l| source[l.source_range.clone()].trim() != "$$");
                if !has_body {
                    return false;
                }
                let is_edge = block_lines
                    .first()
                    .is_some_and(|l| l.line_index == line.line_index)
                    || block_lines
                        .last()
                        .is_some_and(|l| l.line_index == line.line_index);
                is_edge && source[line_range.clone()].trim() == "$$"
            }
            LineBlockKind::FrontmatterLine { .. } => {
                if policy.raw_frontmatter {
                    return false;
                }
                let Some(fm) = &self.projection.syntax.frontmatter else {
                    return false;
                };
                let has_body = self.projection.lines.iter().any(|l| {
                    matches!(l.block, LineBlockKind::FrontmatterLine { .. })
                        && l.source_range.start >= fm.yaml.start
                        && l.source_range.end <= fm.yaml.end
                });
                if !has_body {
                    return false;
                }
                line_range.start < fm.yaml.start || line_range.start > fm.yaml.end
            }
            LineBlockKind::TableLine { table_index, .. } => {
                if policy.raw_table == Some(table_index) {
                    return false;
                }
                self.projection
                    .syntax
                    .tables
                    .get(table_index)
                    .and_then(|t| t.lines.get(1))
                    .is_some_and(|delim| delim == line_range)
            }
            _ => false,
        }
    }

    pub fn ensure_code_body_line(&mut self, code_index: usize) -> bool {
        if self.is_read_only() {
            return false;
        }
        self.cancel_preedit();
        let Some(code) = self.projection.syntax.codes.get(code_index).cloned() else {
            return false;
        };
        if !code.is_fenced {
            return false;
        }
        let has_body = self.projection.lines.iter().any(|l| {
            matches!(
                l.block,
                LineBlockKind::CodeLine {
                    code_index: ci,
                    is_fence_edge: false,
                    ..
                } if ci == code_index
            )
        });
        if has_body {
            self.document
                .set_selection(Selection::caret(code.body.start));
            self.rebuild_projection();
            return true;
        }
        let insert_at = code.body.start;
        let ts = current_timestamp_ms();
        let _ = self.document.replace(
            insert_at..insert_at,
            "\n",
            Selection::caret(insert_at),
            UndoGroup::None,
            ts,
        );
        self.rebuild_projection();
        true
    }

    fn snap_into_styled_table_if_needed(&mut self, from_above: bool, policy: LiveBlockPolicy) {
        if self.mode != ViewMode::LivePreview {
            return;
        }
        let head = self.document.selection().head;
        let Some((t_idx, table)) = self.projection.syntax.table_at(head) else {
            return;
        };
        if policy.raw_table == Some(t_idx) || table.cell_at_offset(head).is_some() {
            return;
        }
        let target_row = if table
            .lines
            .get(1)
            .is_some_and(|l| l.start <= head && head <= l.end)
        {
            if from_above {
                1.min(table.row_count().saturating_sub(1))
            } else {
                0
            }
        } else {
            let line_idx = table
                .lines
                .iter()
                .position(|l| l.start <= head && head <= l.end)
                .unwrap_or(0);
            if line_idx == 0 {
                0
            } else {
                (line_idx - 1).min(table.row_count().saturating_sub(1))
            }
        };
        let target_col = if from_above {
            0
        } else {
            table.col_count().saturating_sub(1)
        };
        if let Some(span) = table.cell_span(target_row, target_col) {
            let offset = if from_above {
                span.content.start
            } else {
                span.content.end
            };
            self.document.set_selection(Selection::caret(offset));
            self.rebuild_projection();
        }
    }

    pub fn move_up_down_live(&mut self, down: bool, extend: bool, policy: LiveBlockPolicy) {
        if !extend && self.styled_table_cell_at_caret(policy).is_some() {
            let _ = self.table_vertical_move(down);
            return;
        }
        let prev_sel = self.document.selection();
        self.move_up_down(down, extend);
        if extend || self.mode != ViewMode::LivePreview {
            return;
        }
        for _ in 0..8 {
            let head = self.document.selection().head;
            let lr = self.document.line_range_at(head);
            if !self.is_hidden_delimiter_line(&lr, policy) {
                self.snap_into_styled_table_if_needed(down, policy);
                return;
            }
            let at_edge = if down {
                lr.end >= self.document.source().len()
            } else {
                lr.start == 0
            };
            if at_edge {
                self.document.set_selection(prev_sel);
                self.rebuild_projection();
                return;
            }
            self.move_up_down(down, false);
        }
        self.snap_into_styled_table_if_needed(down, policy);
    }

    pub fn move_horizontal_live(&mut self, right: bool, extend: bool, policy: LiveBlockPolicy) {
        if self.styled_table_cell_at_caret(policy).is_some() {
            let _ = self.table_horizontal_move(right, extend);
            return;
        }
        let prev_sel = self.document.selection();
        if right {
            self.move_right(extend);
        } else {
            self.move_left(extend);
        }
        if extend || self.mode != ViewMode::LivePreview {
            return;
        }
        for _ in 0..12 {
            let head = self.document.selection().head;
            let lr = self.document.line_range_at(head);
            if !self.is_hidden_delimiter_line(&lr, policy) {
                self.snap_into_styled_table_if_needed(right, policy);
                return;
            }
            let source_len = self.document.source().len();
            if right {
                if lr.end >= source_len {
                    self.document.set_selection(prev_sel);
                    self.rebuild_projection();
                    return;
                }
                self.document.set_selection(Selection::caret(lr.end + 1));
                self.rebuild_projection();
            } else {
                if lr.start == 0 {
                    self.document.set_selection(prev_sel);
                    self.rebuild_projection();
                    return;
                }
                self.document.set_selection(Selection::caret(lr.start - 1));
                self.rebuild_projection();
            }
        }
        self.snap_into_styled_table_if_needed(right, policy);
    }

    pub fn backspace_live(&mut self, policy: LiveBlockPolicy) -> bool {
        if self.styled_table_cell_at_caret(policy).is_some() {
            return self.table_backspace();
        }
        if self.mode == ViewMode::LivePreview && self.document.selection().is_empty() {
            let head = self.document.selection().head;
            if head > 0 {
                let lr = self.document.line_range_at(head);
                if head == lr.start {
                    let prev_lr = self.document.line_range_at(lr.start - 1);
                    if self.is_hidden_delimiter_line(&prev_lr, policy) {
                        return false;
                    }
                }
            }
        }
        self.backspace()
    }

    pub fn delete_forward_live(&mut self, policy: LiveBlockPolicy) -> bool {
        if self.styled_table_cell_at_caret(policy).is_some() {
            return self.table_delete_forward();
        }
        if self.mode == ViewMode::LivePreview && self.document.selection().is_empty() {
            let head = self.document.selection().head;
            let source_len = self.document.source().len();
            if head < source_len {
                let lr = self.document.line_range_at(head);
                if head == lr.end && lr.end < source_len {
                    let next_lr = self.document.line_range_at(lr.end + 1);
                    if self.is_hidden_delimiter_line(&next_lr, policy) {
                        return false;
                    }
                }
            }
        }
        self.delete_forward()
    }

    pub fn delete_word_live(&mut self, right: bool, policy: LiveBlockPolicy) -> bool {
        if self.styled_table_cell_at_caret(policy).is_some() {
            return self.table_delete_word(right);
        }
        if self.mode == ViewMode::LivePreview && self.document.selection().is_empty() {
            let head = self.document.selection().head;
            let lr = self.document.line_range_at(head);
            if !right && head == lr.start && lr.start > 0 {
                let prev_lr = self.document.line_range_at(lr.start - 1);
                if self.is_hidden_delimiter_line(&prev_lr, policy) {
                    return false;
                }
            } else if right && head == lr.end && lr.end < self.document.source().len() {
                let next_lr = self.document.line_range_at(lr.end + 1);
                if self.is_hidden_delimiter_line(&next_lr, policy) {
                    return false;
                }
            }
        }
        if right {
            self.delete_word_right()
        } else {
            self.delete_word_left()
        }
    }

    // ---- UTF-16 Text-Service / IME Adapter ----

    fn compose_visible_view(&self) -> (String, Range<usize>, Option<Range<usize>>) {
        let vis = &self.projection.visible_text;
        let Some(stage) = &self.staged else {
            let sel = self.document.selection();
            let a = self.projection.source_to_visible(sel.anchor);
            let h = self.projection.source_to_visible(sel.head);
            return (vis.clone(), a..h, None);
        };
        let r_start = self
            .projection
            .source_to_visible(stage.replace_source_range.start);
        let r_end = self
            .projection
            .source_to_visible(stage.replace_source_range.end);
        let mut out = String::with_capacity(vis.len() + stage.text.len());
        out.push_str(&vis[..r_start]);
        out.push_str(&stage.text);
        out.push_str(&vis[r_end..]);
        let marked = r_start..(r_start + stage.text.len());
        let sel_start_byte = r_start + utf16_to_byte(&stage.text, stage.selection_utf16.start);
        let sel_end_byte = r_start + utf16_to_byte(&stage.text, stage.selection_utf16.end);
        (out, sel_start_byte..sel_end_byte, Some(marked))
    }

    pub fn text_length_utf16(&self) -> usize {
        let (vis, _, _) = self.compose_visible_view();
        vis.encode_utf16().count()
    }

    pub fn text_for_range_utf16(&self, range_utf16: Range<usize>) -> (String, Range<usize>) {
        let (vis, _, _) = self.compose_visible_view();
        let start = utf16_to_byte(&vis, range_utf16.start);
        let end = utf16_to_byte(&vis, range_utf16.end).max(start);
        let actual = byte_to_utf16(&vis, start)..byte_to_utf16(&vis, end);
        (vis[start..end].to_owned(), actual)
    }

    pub fn selected_range_utf16(&self) -> (Range<usize>, bool) {
        let (vis, sel_bytes, _) = self.compose_visible_view();
        let reversed = sel_bytes.start > sel_bytes.end;
        let lo = sel_bytes.start.min(sel_bytes.end);
        let hi = sel_bytes.start.max(sel_bytes.end);
        (byte_to_utf16(&vis, lo)..byte_to_utf16(&vis, hi), reversed)
    }

    pub fn marked_range_utf16(&self) -> Option<Range<usize>> {
        let (vis, _, marked) = self.compose_visible_view();
        marked.map(|r| byte_to_utf16(&vis, r.start)..byte_to_utf16(&vis, r.end))
    }

    pub fn set_selected_range_utf16(&mut self, range_utf16: Range<usize>) {
        self.cancel_preedit();
        let vis = &self.projection.visible_text;
        let s = self
            .projection
            .visible_to_source(utf16_to_byte(vis, range_utf16.start));
        let e = self
            .projection
            .visible_to_source(utf16_to_byte(vis, range_utf16.end));
        self.document.set_selection(Selection::new(s, e));
        self.rebuild_projection();
    }

    /// Map a UTF-16 range inside `compose_visible_view()` back to canonical source byte offsets,
    /// accurately accounting for any active IME `self.staged` preedit text at any line/column.
    fn composed_utf16_range_to_source(&self, range_utf16: Range<usize>) -> Range<usize> {
        let (vis, _, _) = self.compose_visible_view();
        let s = utf16_to_byte(&vis, range_utf16.start);
        let e = utf16_to_byte(&vis, range_utf16.end).max(s);

        let Some(stage) = &self.staged else {
            return self.projection.visible_to_source(s)..self.projection.visible_to_source(e);
        };

        let r_start = self
            .projection
            .source_to_visible(stage.replace_source_range.start);
        let r_end = self
            .projection
            .source_to_visible(stage.replace_source_range.end);
        let stage_vis_end = r_start + stage.text.len();

        let map_pos = |pos: usize, is_end: bool| -> usize {
            if pos < r_start {
                self.projection.visible_to_source(pos)
            } else if pos <= stage_vis_end {
                if is_end {
                    if pos == r_start && s == e {
                        stage.replace_source_range.start
                    } else {
                        stage.replace_source_range.end
                    }
                } else {
                    stage.replace_source_range.start
                }
            } else {
                let base_vis = r_end + (pos - stage_vis_end);
                self.projection.visible_to_source(base_vis)
            }
        };

        let src_s = map_pos(s, false);
        let src_e = map_pos(e, true);
        src_s.min(src_e)..src_s.max(src_e)
    }

    pub fn replace_text_in_range_utf16(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
    ) -> bool {
        if self.is_read_only() {
            return false;
        }
        let target_src_range = if let Some(r16) = range_utf16 {
            self.composed_utf16_range_to_source(r16)
        } else if let Some(stage) = &self.staged {
            stage.replace_source_range.clone()
        } else {
            self.document.selection().range()
        };

        self.staged = None;
        let ts = current_timestamp_ms();
        let normalized = text.replace("\r\n", "\n");
        let caret = target_src_range.start + normalized.len();
        let _ = self.document.replace(
            target_src_range,
            &normalized,
            Selection::caret(caret),
            UndoGroup::Insert,
            ts,
        );
        self.rebuild_projection();
        true
    }

    pub fn replace_and_mark_text_in_range_utf16(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) {
        if self.is_read_only() {
            return;
        }
        let replace_source_range = if let Some(r16) = range_utf16 {
            self.composed_utf16_range_to_source(r16)
        } else if let Some(stage) = &self.staged {
            stage.replace_source_range.clone()
        } else {
            self.document.selection().range()
        };

        if new_text.is_empty() {
            self.staged = None;
            return;
        }

        let u16_len = new_text.encode_utf16().count();
        let sel16 = new_selected_range_utf16.unwrap_or(u16_len..u16_len);
        self.staged = Some(PreeditStage {
            replace_source_range,
            text: new_text.to_owned(),
            selection_utf16: sel16.start.min(u16_len)..sel16.end.min(u16_len),
        });
    }

    pub fn unmark_text(&mut self) {
        if let Some(stage) = self.staged.take()
            && !stage.text.is_empty()
        {
            let ts = current_timestamp_ms();
            let caret = stage.replace_source_range.start + stage.text.len();
            let _ = self.document.replace(
                stage.replace_source_range,
                &stage.text,
                Selection::caret(caret),
                UndoGroup::Insert,
                ts,
            );
            self.rebuild_projection();
        }
    }

    pub fn active_preedit_visible(&self) -> Option<(&str, Range<usize>)> {
        let stage = self.staged.as_ref()?;
        let r_start = self
            .projection
            .source_to_visible(stage.replace_source_range.start);
        let r_end = self
            .projection
            .source_to_visible(stage.replace_source_range.end);
        Some((&stage.text, r_start..r_end))
    }

    pub fn display_text_with_preedit(&self) -> (String, Range<usize>, Option<Range<usize>>) {
        self.compose_visible_view()
    }
}

fn build_table_markdown(rows: usize, cols: usize) -> String {
    let cols = cols.clamp(1, 10);
    let rows = rows.clamp(1, 20);
    let header = format!(
        "| {} |",
        (1..=cols)
            .map(|i| format!("列 {i}"))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    let delim = format!("| {} |", vec!["---"; cols].join(" | "));
    let row_line = format!("| {} |", vec![" "; cols].join(" | "));
    let mut lines = vec![header, delim];
    for _ in 0..rows {
        lines.push(row_line.clone());
    }
    lines.join("\n")
}

fn nth_char_byte(s: &str, line: Range<usize>, char_col: usize) -> usize {
    let slice = &s[line.clone()];
    for (idx, (b, _)) in slice.char_indices().enumerate() {
        if idx == char_col {
            return line.start + b;
        }
    }
    line.end
}

fn is_http_url(s: &str) -> bool {
    (s.starts_with("http://") || s.starts_with("https://"))
        && !s.contains(char::is_whitespace)
        && s.len() > 8
}

fn parse_ordered_prefix(trimmed: &str) -> Option<(usize, char, usize)> {
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let sep = trimmed.as_bytes().get(digits).copied()?;
    if sep != b'.' && sep != b')' {
        return None;
    }
    if trimmed.as_bytes().get(digits + 1) != Some(&b' ') {
        return None;
    }
    let num: usize = trimmed[..digits].parse().ok()?;
    Some((num, sep as char, digits + 2))
}

enum LineContinuation {
    ExitPrefix,
    Prefix(String),
}

fn compute_line_continuation(line: &str, cursor_in_line: usize) -> Option<LineContinuation> {
    let indent_len = line
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];

    if let Some(after_bullet) = rest
        .strip_prefix("- [ ] ")
        .or_else(|| rest.strip_prefix("- [x] "))
        .or_else(|| rest.strip_prefix("- [X] "))
    {
        if cursor_in_line < indent_len + 6 {
            return None;
        }
        if after_bullet.trim().is_empty() {
            return Some(LineContinuation::ExitPrefix);
        }
        return Some(LineContinuation::Prefix(format!("{indent}- [ ] ")));
    }

    for marker in ["- ", "* ", "+ "] {
        if let Some(after) = rest.strip_prefix(marker) {
            if cursor_in_line < indent_len + marker.len() {
                return None;
            }
            if after.trim().is_empty() {
                return Some(LineContinuation::ExitPrefix);
            }
            return Some(LineContinuation::Prefix(format!("{indent}{marker}")));
        }
    }

    if let Some((num, sep, len)) = parse_ordered_prefix(rest) {
        if cursor_in_line < indent_len + len {
            return None;
        }
        if rest[len..].trim().is_empty() {
            return Some(LineContinuation::ExitPrefix);
        }
        return Some(LineContinuation::Prefix(format!(
            "{indent}{}{sep} ",
            num.saturating_add(1)
        )));
    }

    if let Some(after_q) = rest.strip_prefix("> ") {
        if cursor_in_line < indent_len + 2 {
            return None;
        }
        if after_q.trim().is_empty() {
            return Some(LineContinuation::ExitPrefix);
        }
        return Some(LineContinuation::Prefix(format!("{indent}> ")));
    }

    None
}

fn structural_prefix_len_at_cursor(before: &str) -> Option<usize> {
    let trimmed = before.trim_start();
    let leading = before.len() - trimmed.len();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed.len() == hashes + 1 && trimmed.ends_with(' ') {
        return Some(before.len());
    }
    if matches!(
        trimmed,
        "- " | "* " | "+ " | "> " | "- [ ] " | "- [x] " | "- [X] "
    ) {
        return Some(leading + trimmed.len());
    }
    None
}

pub fn clamp_selection_pair(source: &str, a: usize, b: usize) -> Selection {
    Selection::new(
        clamp_to_char_boundary(source, a),
        clamp_to_char_boundary(source, b),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_url_onto_selection_creates_markdown_link() {
        let mut ed = Editor::new("查看 官网 文档");
        let start = ed.document.source().find("官网").unwrap();
        let end = start + "官网".len();
        ed.set_selection(Selection::new(start, end));
        assert!(ed.insert_text("https://marktype.dev"));
        assert_eq!(
            ed.document.source(),
            "查看 [官网](https://marktype.dev) 文档"
        );
    }

    #[test]
    fn list_continuation_and_empty_exit_work_and_undo_cleanly() {
        let mut ed = Editor::new("- 第一条");
        ed.set_selection(Selection::caret(ed.document.source().len()));
        ed.insert_newline();
        assert_eq!(ed.document.source(), "- 第一条\n- ");
        ed.insert_newline();
        assert_eq!(ed.document.source(), "- 第一条\n");
    }

    #[test]
    fn ime_preedit_never_pollutes_committed_snapshot() {
        let mut ed = Editor::new("你好");
        let end = ed.document.source().len();
        ed.set_selection(Selection::caret(end));
        let end_u16 = byte_to_utf16(ed.document.source(), end);
        ed.replace_and_mark_text_in_range_utf16(Some(end_u16..end_u16), "shijie", Some(6..6));
        assert!(ed.has_preedit());
        assert_eq!(ed.snapshot().source.as_ref(), "你好");
        assert!(ed.marked_range_utf16().is_some());
        ed.replace_text_in_range_utf16(None, "世界");
        assert!(!ed.has_preedit());
        assert_eq!(ed.snapshot().source.as_ref(), "你好世界");
    }

    #[test]
    fn table_and_task_operations_are_single_undoable() {
        let mut ed = Editor::new("- [ ] 任务");
        let cb = ed.projection().syntax.list_items[0]
            .task
            .as_ref()
            .unwrap()
            .0
            .clone();
        assert!(ed.toggle_task_checkbox(cb));
        assert_eq!(ed.document.source(), "- [x] 任务");
        assert!(ed.undo());
        assert_eq!(ed.document.source(), "- [ ] 任务");
    }

    #[test]
    fn midline_multistep_ime_composition_preserves_trailing_text() {
        let mut ed = Editor::new("Hello 世界");
        let mid = "Hello ".len();
        ed.set_selection(Selection::caret(mid));
        let u16_mid = byte_to_utf16(ed.document.source(), mid);

        ed.replace_and_mark_text_in_range_utf16(Some(u16_mid..u16_mid), "ni", Some(2..2));
        ed.replace_and_mark_text_in_range_utf16(Some(u16_mid..(u16_mid + 2)), "nih", Some(3..3));
        ed.replace_and_mark_text_in_range_utf16(Some(u16_mid..(u16_mid + 3)), "nihao", Some(5..5));
        ed.replace_text_in_range_utf16(Some(u16_mid..(u16_mid + 5)), "你好");
        assert_eq!(ed.document.source(), "Hello 你好世界");
    }

    #[test]
    fn slash_command_insertion_is_single_undoable() {
        let mut ed = Editor::new("/table");
        ed.set_selection(Selection::caret(6));
        let strip = ed.detect_slash_trigger_range();
        assert!(strip.is_some());
        assert!(ed.apply_format_with_strip(FormatAction::Table { rows: 1, cols: 2 }, strip));
        assert!(ed.document.source().starts_with("| 列 1 | 列 2 |"));
        assert!(ed.undo());
        assert_eq!(ed.document.source(), "/table");
    }

    #[test]
    fn table_add_row_and_column_preserve_trailing_newline_before_next_paragraph() {
        let mut ed = Editor::new("| A | B |\n| --- | --- |\n| 1 | 2 |\n\nAfter paragraph.");
        assert!(ed.table_add_row(0));
        assert!(
            ed.document
                .source()
                .contains("| 1 | 2 |\n|   |   |\n\nAfter paragraph.")
        );
        assert!(ed.table_add_column(0));
        assert!(ed.document.source().ends_with("\n\nAfter paragraph."));
    }

    #[test]
    fn toggle_inline_wrap_adjacent_to_multibyte_utf8_never_panics() {
        let mut ed = Editor::new("中文");
        let mid = "中".len(); // byte index 3, inside 6-byte string, open="**".len()==2
        ed.set_selection(Selection::caret(mid));
        assert!(ed.apply_format(FormatAction::Bold, false));
        assert_eq!(ed.document.source(), "中****文");
        assert!(ed.apply_format(FormatAction::Bold, false));
        assert_eq!(ed.document.source(), "中文");

        let mut ed2 = Editor::new("中`a`文");
        let s = "中`".len();
        let e = "中`a".len();
        ed2.set_selection(Selection::new(s, e));
        assert!(ed2.apply_format(FormatAction::Code, false));
        assert_eq!(ed2.document.source(), "中a文");
    }

    #[test]
    fn bold_then_italic_produces_bold_italic_and_toggles_cleanly() {
        let mut ed = Editor::new("hello");
        ed.set_selection(Selection::new(0, 5));
        assert!(ed.apply_format(FormatAction::Bold, false));
        assert_eq!(ed.document.source(), "**hello**");

        assert!(ed.apply_format(FormatAction::Italic, false));
        assert_eq!(ed.document.source(), "***hello***");

        assert!(ed.apply_format(FormatAction::Italic, false));
        assert_eq!(ed.document.source(), "**hello**");

        assert!(ed.apply_format(FormatAction::Bold, false));
        assert_eq!(ed.document.source(), "hello");
    }

    #[test]
    fn insert_text_with_crlf_places_caret_at_end_of_pasted_text() {
        let mut ed = Editor::new("prefix suffix");
        let mid = "prefix ".len();
        ed.set_selection(Selection::caret(mid));
        assert!(ed.insert_text("line1\r\nline2\r\n"));
        assert_eq!(ed.document.source(), "prefix line1\nline2\nsuffix");
        assert_eq!(
            ed.selection(),
            Selection::caret(mid + "line1\nline2\n".len())
        );
    }

    #[test]
    fn ordered_list_usize_max_continuation_never_overflows() {
        let mut ed = Editor::new(format!("{}. item", usize::MAX));
        ed.set_selection(Selection::caret(ed.document.source().len()));
        assert!(ed.insert_newline());
        assert!(
            ed.document
                .source()
                .ends_with(&format!("\n{}. ", usize::MAX))
        );
    }

    #[test]
    fn set_code_language_preserves_indented_fence() {
        let mut ed = Editor::new("- item\n  ```rust\n  fn x() {}\n  ```");
        assert!(ed.set_code_language(0, "python\nmalicious"));
        assert!(ed.document.source().contains("\n  ```pythonmalicious\n"));
        assert!(!ed.document.source().starts_with("- item\npython"));
    }

    #[test]
    fn smart_enter_and_backspace_do_not_trigger_inside_code_blocks_or_frontmatter() {
        let src = "---\ntitle: - foo\n---\n\n```md\n- item\n```\n";
        let mut ed = Editor::new(src);
        let fm_end = src.find("- foo").unwrap() + "- foo".len();
        ed.set_selection(Selection::caret(fm_end));
        assert!(ed.insert_newline());
        assert!(!ed.document.source().contains("- foo\n- "));

        let mut ed2 = Editor::new(src);
        let code_end = src.find("- item").unwrap() + "- item".len();
        ed2.set_selection(Selection::caret(code_end));
        assert!(ed2.insert_newline());
        assert!(!ed2.document.source().contains("- item\n- "));

        let src_empty_bullet = "```md\n- \n```\n";
        let mut ed3 = Editor::new(src_empty_bullet);
        let empty_end = src_empty_bullet.find("- ").unwrap() + 2;
        ed3.set_selection(Selection::caret(empty_end));
        assert!(ed3.backspace());
        // Inside fenced code block, Backspace deletes just one char (' '), not the structural "- ".
        assert_eq!(ed3.document.source(), "```md\n-\n```\n");
    }

    #[test]
    fn toggle_task_checkbox_rejects_mid_char_boundary_without_panicking() {
        let mut ed = Editor::new("- [ ] 你好世界");
        let idx = ed.document.source().find('你').unwrap();
        assert!(!ed.toggle_task_checkbox((idx + 1)..(idx + 4)));
    }

    #[test]
    fn table_tab_enter_and_vertical_move_skip_delimiter_and_auto_add_row() {
        let mut ed = Editor::new("| A | B |\n| --- | --- |\n| 1 | 2 |\n\nAfter");
        let a_pos = ed.document.source().find("A").unwrap() + 1;
        ed.set_selection(Selection::caret(a_pos));

        // Tab -> B (selected)
        assert!(ed.table_tab(false));
        assert_eq!(ed.selected_text(), "B");

        // Tab -> row 1 col 0 ("1")
        assert!(ed.table_tab(false));
        assert_eq!(ed.selected_text(), "1");

        // Shift+Tab -> back to B
        assert!(ed.table_tab(true));
        assert_eq!(ed.selected_text(), "B");

        // Down from header col 1 -> body col 1 ("2"), skipping delimiter line
        assert!(ed.table_vertical_move(true));
        let (_, r, c, _) = ed.table_cell_at_caret().unwrap();
        assert_eq!((r, c), (1, 1));

        // Up from body col 1 -> header col 1
        assert!(ed.table_vertical_move(false));
        let (_, r2, c2, _) = ed.table_cell_at_caret().unwrap();
        assert_eq!((r2, c2), (0, 1));

        // Move to last cell ("2") and press Tab -> auto-adds row and focuses (2, 0)
        assert!(ed.table_move_cell(0, 1, 1, false));
        assert!(ed.table_tab(false));
        let (_, r3, c3, _) = ed.table_cell_at_caret().unwrap();
        assert_eq!((r3, c3), (2, 0));

        // Enter on last row exits table onto the line below
        assert!(ed.table_enter());
        assert!(ed.table_cell_at_caret().is_none());
        assert!(ed.document.source()[ed.selection().head..].ends_with("After"));
    }

    #[test]
    fn table_backspace_delete_and_insert_preserve_pipes_and_retype() {
        let mut ed = Editor::new("| 列A | 列B |\n| --- | --- |\n| X | Y |");
        let x_end = ed.document.source().find('X').unwrap() + 1;
        ed.set_selection(Selection::caret(x_end));

        assert!(ed.table_backspace());
        // Cell is now empty `|  |` (`content` is 0 chars), subsequent backspace must NOT eat `|`
        assert!(!ed.table_backspace());
        assert!(!ed.table_delete_forward());
        assert!(!ed.table_delete_word(false));
        assert!(!ed.table_delete_word(true));
        assert!(ed.document.source().contains("|  | Y |"));

        // Re-typing in empty cell works cleanly and escapes pipes / strips newlines
        assert!(ed.table_insert_text("a|b\nc"));
        assert!(ed.document.source().contains("| a\\|b c | Y |"));
    }

    #[test]
    fn live_navigation_and_backspace_protect_hidden_delimiters() {
        let md = "---\ntitle: demo\n---\n\n```rust\nlet x = 1;\n```\n\n$$\na + b\n$$\n\nEnd";
        let mut ed = Editor::new(md);
        let policy = LiveBlockPolicy::default();

        // Inside frontmatter YAML line: Up cannot enter `---`, Backspace at start cannot eat `\n`
        let yaml_start = md.find("title: demo").unwrap();
        ed.set_selection(Selection::caret(yaml_start));
        assert!(!ed.backspace_live(policy));
        ed.move_up_down_live(false, false, policy);
        assert_eq!(ed.selection().head, yaml_start);

        // Down from frontmatter jumps over closing `---` to paragraph/code body
        ed.move_up_down_live(true, false, policy);
        assert!(
            !ed.is_hidden_delimiter_line(&ed.document.line_range_at(ed.selection().head), policy)
        );

        // Inside code block body: Backspace at line start & Delete at line end protect fences
        let code_start = md.find("let x = 1;").unwrap();
        let code_end = code_start + "let x = 1;".len();
        ed.set_selection(Selection::caret(code_start));
        assert!(!ed.backspace_live(policy));
        ed.set_selection(Selection::caret(code_end));
        assert!(!ed.delete_forward_live(policy));

        // Inside multiline DisplayMath body: Backspace/Delete protect `$$`
        let math_start = md.find("a + b").unwrap();
        let math_end = math_start + "a + b".len();
        ed.set_selection(Selection::caret(math_start));
        assert!(!ed.backspace_live(policy));
        ed.set_selection(Selection::caret(math_end));
        assert!(!ed.delete_forward_live(policy));
    }
}
