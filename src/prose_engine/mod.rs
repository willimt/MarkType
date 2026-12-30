//! MarkType's structured ProseMirror editor engine.
//!
//! Wraps the headless [`crate::rich_editor`] kernel (ProseMirror document tree,
//! invertible transactions, Tiptap StarterKit, TableKit, task lists, input/paste
//! rules, typography and GFM Markdown codec) behind a focused API for the GPUI
//! block-tree canvas and workbench.

mod baseline;
mod blocks;
mod clipboard;
mod drag;
mod input;
mod preedit;
mod queries;
mod selection;

#[cfg(test)]
mod tests;

pub use preedit::Preedit;

use baseline::{
    Baseline, VerifiedBlock, is_empty_paragraph, is_spacing, normalize_line_endings_with_map,
    same_blocks,
};

use crate::rich_editor::{
    commands::BoxCommand,
    extensions::{ExtensionManager, is_history_transaction, kit, redo, undo, undo_depth},
    formats::{DocFormat, MarkdownFormat, MarkdownNames},
    model::{Fragment, Node, Schema},
    state::{EditorState, EditorStateConfig, Selection, Transaction, TransactionOrigin},
};
use serde_json::{Value, json};
use std::sync::LazyLock;

// Extension definitions, command factories and compiled input rules are
// immutable. Each EditorState::create initializes its own plugin state,
// including the selection, undo history and outstanding input rules.
static EXTENSIONS: LazyLock<ExtensionManager> = LazyLock::new(|| {
    ExtensionManager::new(vec![
        kit::core_keymap(),
        kit::starter_kit().configure(json!({ "typography": false })),
        kit::table_kit().configure(json!({
            "table": { "allowCrossCellTextSelection": true }
        })),
    ])
    .expect("MarkType ProseMirror schema is valid")
});

static EDITOR_CONFIG: LazyLock<EditorStateConfig> = LazyLock::new(|| {
    EditorStateConfig::new(EXTENSIONS.schema().clone()).plugins(EXTENSIONS.plugins())
});

struct MarkdownCache {
    revision: u64,
    text: String,
    verified: Option<VerifiedBlock>,
}

// Keep a small record for each whole-document replacement still reachable
// in undo/redo. Auto-save protection must outlive the optional source cache.
struct ReplacementBoundary {
    depth: usize,
    history_marker: u64,
    before: Node,
    after: Node,
    crlf: bool,
    source: Option<Box<ReplacementSource>>,
    /// When the parsed block index is evicted, keep just its original bytes.
    raw: Option<String>,
}

// ProseMirror's history restores nodes, not the Markdown spelling used to
// create them. A whole-document replacement (for example relinking images)
// also changes the source baseline. Exchange it at that exact undo boundary,
// including when two spellings have identical nodes. Ordinary typing does
// not allocate a checkpoint or retain another copy of the Markdown.
struct ReplacementSource {
    baseline: Baseline,
    bytes: usize,
}

const MAX_REPLACEMENTS: usize = 16;
const MAX_REPLACEMENT_BYTES: usize = 8 * 1024 * 1024;

fn baseline_bytes(baseline: &Baseline) -> usize {
    // The nodes share their storage with the undo history. Charge the source
    // and the owned strings, ranges and index vectors of the block lookup.
    baseline.source.capacity()
        + std::mem::size_of_val(baseline.entries.as_slice())
        + baseline.by_key.capacity() * size_of::<(String, Vec<usize>)>()
        + baseline
            .by_key
            .iter()
            .map(|(key, indices)| key.capacity() + indices.capacity() * size_of::<usize>())
            .sum::<usize>()
}

/// Live ProseMirror document session shared between a tab and its GPUI canvas.
pub struct ProseEngine {
    markdown: MarkdownFormat,
    state: EditorState,
    revision: u64,
    cached_markdown: Option<MarkdownCache>,
    preedit: Option<Preedit>,
    preedit_saved: Option<EditorState>,
    last_op_was_delete: bool,
    /// The source the document was last read from, by top-level block.
    baseline: Baseline,
    replacements: Vec<ReplacementBoundary>,
    /// The source editor's checkpoint for this whole-document baseline.
    pub(crate) history_marker: u64,
    /// A visual history step had no verifiable source left. Do not silently
    /// persist reserialized Markdown, even if the user switches editors.
    pub(crate) unverified_history: bool,
    /// The source used CRLF line endings; written back with them.
    crlf: bool,
    /// The last source could not be read: the document is not its content.
    load_error: Option<String>,
    /// Document range `(from, to)` touched by plain-text insertion in the active
    /// textblock, eligible for inline Markdown conversion on cursor exit or
    /// post-insert scan. Cleared on load, replace, undo/redo, or block exit.
    pending_inline_md: Option<(usize, usize)>,
}

impl ProseEngine {
    /// Build a new editor session initialized from GFM Markdown `source`.
    pub fn from_markdown(source: &str) -> Self {
        let markdown = MarkdownFormat::new(MarkdownNames::default());
        let mut config = EDITOR_CONFIG.clone();
        let (normalized, norm_to_orig, crlf) = normalize_line_endings_with_map(source);
        let parsed = if normalized.trim().is_empty() {
            Ok(None)
        } else {
            markdown
                .parse_for_open(&config.schema, &normalized)
                .map(Some)
                .map_err(|e| e.to_string())
        };
        let mut spans = Vec::new();
        let mut load_error = None;
        match parsed {
            Ok(Some((doc, found))) => {
                config = config.doc(doc);
                spans = found;
            }
            Ok(None) => {}
            Err(error) => load_error = Some(error),
        }
        let state = EditorState::create(config).unwrap_or_else(|_| {
            load_error = Some("the document could not be opened for visual editing".into());
            spans.clear();
            EditorState::create(EDITOR_CONFIG.clone()).expect("empty editor state")
        });
        let baseline = Baseline::new(
            &markdown,
            state.doc(),
            &spans,
            &normalized,
            source.to_owned(),
            &norm_to_orig,
        );
        Self {
            markdown,
            state,
            revision: 1,
            cached_markdown: None,
            preedit: None,
            preedit_saved: None,
            last_op_was_delete: false,
            baseline,
            replacements: Vec::new(),
            history_marker: 0,
            unverified_history: false,
            crlf,
            load_error,
            pending_inline_md: None,
        }
    }

    fn load(&mut self, source: &str) {
        let revision = self.revision + 1;
        let unverified = self.unverified_history;
        *self = Self::from_markdown(source);
        self.revision = revision;
        self.unverified_history = unverified;
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn schema(&self) -> &Schema {
        self.state.schema()
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn doc(&self) -> &Node {
        self.state.doc()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn selection(&self) -> &Selection {
        self.state.selection()
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    /// Borrow the synchronized source without copying the whole document.
    pub fn markdown(&mut self) -> &str {
        if self
            .cached_markdown
            .as_ref()
            .is_none_or(|cache| cache.revision != self.revision)
        {
            let (text, verified) = self.write_markdown();
            self.cached_markdown = Some(MarkdownCache {
                revision: self.revision,
                text,
                verified,
            });
        }
        &self.cached_markdown.as_ref().unwrap().text
    }

    pub fn to_markdown(&mut self) -> String {
        self.markdown().to_owned()
    }

    pub fn snapshot_markdown(&self) -> String {
        if let Some(cache) = &self.cached_markdown
            && cache.revision == self.revision
        {
            return cache.text.clone();
        }
        self.write_markdown().0
    }

    fn write_markdown(&self) -> (String, Option<VerifiedBlock>) {
        if self.load_error.is_some() {
            return (self.baseline.source.clone(), None);
        }
        let doc = match &self.preedit_saved {
            Some(saved) => saved.doc(),
            None => self.state.doc(),
        };
        self.write_markdown_for(doc)
    }

    fn write_markdown_for(&self, doc: &Node) -> (String, Option<VerifiedBlock>) {
        if Self::is_doc_empty(doc) {
            if self.baseline.source.trim().is_empty() {
                return (self.baseline.source.clone(), None);
            }
            return (String::new(), None);
        }
        let schema = self.state.schema();
        let read = |text: &str| {
            let (normalized, offsets, _) = normalize_line_endings_with_map(text);
            let (node, spans) = self.markdown.parse_blocks(schema, &normalized).ok()?;
            Some((node, spans, offsets))
        };
        let mut canonical: Option<(String, Option<Node>)> = None;
        for minimal in [true, false] {
            let candidate = self.splice(doc, minimal);
            if let Some(cache) = &self.cached_markdown
                && let Some(previous) = &cache.verified
                && let Some(previous) =
                    previous.for_block(self.selection().resolved_head().index(0), &cache.text)
                && let Some(verified) =
                    previous.validate_edit(&self.markdown, doc, &cache.text, &candidate)
            {
                return (candidate, Some(verified));
            }
            let Some((back, spans, offsets)) = read(&candidate) else {
                continue;
            };
            if &back == doc {
                let verified = VerifiedBlock::from_parse(
                    doc,
                    self.selection().head(),
                    &candidate,
                    &spans,
                    &offsets,
                );
                return (candidate, verified);
            }
            if same_blocks(&back, doc) {
                return (candidate, None);
            }
            let (_, canonical_doc) = canonical.get_or_insert_with(|| {
                let text = self.markdown.serialize(doc).unwrap_or_default();
                let back = read(&text).map(|(doc, _, _)| doc);
                (text, back)
            });
            if canonical_doc.as_ref() == Some(&back) {
                return (candidate, None);
            }
        }
        let text = canonical
            .map(|(text, _)| text)
            .unwrap_or_else(|| self.markdown.serialize(doc).unwrap_or_default());
        (self.with_line_endings(text), None)
    }

    fn with_line_endings(&self, text: String) -> String {
        if self.crlf {
            if text.contains("\r\n") {
                text.replace("\r\n", "\n").replace('\n', "\r\n")
            } else {
                text.replace('\n', "\r\n")
            }
        } else {
            text
        }
    }

    fn splice(&self, doc: &Node, minimal: bool) -> String {
        let base = &self.baseline;
        let src = base.source.as_str();
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let double_eol = if self.crlf { "\r\n\r\n" } else { "\n\n" };
        let mut out = String::with_capacity(src.len());
        let mut prev: Option<usize> = None;
        let mut expected = 0;
        let mut wrote = false;
        for i in 0..doc.child_count() {
            let node = doc.child(i);
            if is_empty_paragraph(node) {
                continue;
            }
            match base.find(&self.markdown, node, expected) {
                Some(e) => {
                    let entry = &base.entries[e];
                    let gap = &src[entry.gap.clone()];
                    let adjacent = if wrote {
                        prev.is_some_and(|p| p + 1 == e)
                    } else {
                        e == 0
                    };
                    if adjacent && is_spacing(gap) {
                        out.push_str(gap);
                    } else if wrote {
                        out.push_str(double_eol);
                    }
                    out.push_str(&src[entry.range.clone()]);
                    prev = Some(e);
                    expected = e + 1;
                }
                None => {
                    if wrote {
                        out.push_str(double_eol);
                    }
                    out.push_str(
                        &self.with_line_endings(self.markdown.serialize_block(node, minimal)),
                    );
                    prev = None;
                }
            }
            wrote = true;
        }
        if prev.is_some_and(|p| p + 1 == base.entries.len()) {
            out.push_str(&src[base.trailing.clone()]);
        } else if wrote {
            out.push_str(eol);
        }
        out
    }

    pub fn set_crlf(&mut self, crlf: bool) {
        if self.crlf != crlf {
            self.crlf = crlf;
            self.cached_markdown = None;
        }
    }

    /// Re-anchor the block baseline after an explicit new-file line-ending
    /// normalization on save, without disturbing selection or undo history.
    pub fn sync_line_endings_from_source(&mut self, source: &str) {
        let (normalized, norm_to_orig, crlf) = normalize_line_endings_with_map(source);
        if normalized.trim().is_empty() {
            self.baseline = Baseline::new(
                &self.markdown,
                self.state.doc(),
                &[],
                &normalized,
                source.to_owned(),
                &norm_to_orig,
            );
        } else {
            let schema = self.state.schema();
            if let Ok((_, spans)) = self.markdown.parse_blocks(schema, &normalized) {
                self.baseline = Baseline::new(
                    &self.markdown,
                    self.state.doc(),
                    &spans,
                    &normalized,
                    source.to_owned(),
                    &norm_to_orig,
                );
            }
        }
        self.crlf = crlf;
        self.cached_markdown = None;
    }

    pub fn set_markdown(&mut self, source: &str) {
        self.load(source);
    }

    pub fn replace_markdown(&mut self, source: &str) -> bool {
        self.cancel_preedit();
        if self.load_error.is_some() {
            // The old editor state is an empty placeholder, not the old text.
            // It cannot be used as the previous side of an undo transaction.
            self.load(source);
            return false;
        }
        let (normalized, norm_to_orig, crlf) = normalize_line_endings_with_map(source);
        let schema = self.state.schema().clone();
        let (new_doc, spans) = if normalized.trim().is_empty() {
            let Ok(para) = schema.node("paragraph", None, Fragment::empty(), Vec::new()) else {
                self.load(source);
                return false;
            };
            let Ok(doc) = schema.node(
                schema.top_node_type().name(),
                None,
                Fragment::from(vec![para]),
                Vec::new(),
            ) else {
                self.load(source);
                return false;
            };
            (doc, Vec::new())
        } else {
            match self.markdown.parse_blocks(&schema, &normalized) {
                Ok(parsed) => parsed,
                Err(_) => {
                    self.load(source);
                    return false;
                }
            }
        };
        let before = self.state.doc().clone();
        let doc_size = before.content().size();
        self.close_history();
        let mut tr = self.state.tr();
        tr.set_origin(TransactionOrigin::User);
        if tr
            .replace_with(0, doc_size, new_doc.content().clone())
            .is_err()
        {
            self.load(source);
            return false;
        }
        let applied = self.apply(tr);
        if applied {
            self.close_history();
            let baseline = Baseline::new(
                &self.markdown,
                self.state.doc(),
                &spans,
                &normalized,
                source.to_owned(),
                &norm_to_orig,
            );
            let depth = undo_depth(&self.state);
            let old = std::mem::replace(&mut self.baseline, baseline);
            let old_crlf = std::mem::replace(&mut self.crlf, crlf);
            if depth > 0 {
                self.replacements.push(ReplacementBoundary {
                    depth,
                    history_marker: self.history_marker,
                    before,
                    after: self.state.doc().clone(),
                    crlf: old_crlf,
                    raw: None,
                    source: Some(Box::new(ReplacementSource {
                        bytes: baseline_bytes(&old),
                        baseline: old,
                    })),
                });
                self.limit_replacements(depth);
            }
            self.load_error = None;
            self.cached_markdown = None;
            self.pending_inline_md = None;
        }
        applied
    }

    fn limit_replacements(&mut self, active: usize) {
        // Keep one large-document boundary even when its baseline alone is
        // larger than the small-document budget.
        let (mut count, mut bytes) = self
            .replacements
            .iter()
            .filter_map(|r| r.source.as_ref())
            .fold((0, 0), |(n, bytes), source| (n + 1, bytes + source.bytes));
        while count > 1 && (count > MAX_REPLACEMENTS || bytes > MAX_REPLACEMENT_BYTES) {
            // On a tie prefer keeping the newer source.
            let Some(boundary) = self
                .replacements
                .iter_mut()
                .rev()
                .filter(|r| r.source.is_some())
                .max_by_key(|r| r.depth.abs_diff(active))
            else {
                break;
            };
            let removed = boundary.source.take().unwrap();
            boundary.raw = Some(removed.baseline.source);
            count -= 1;
            bytes -= removed.bytes;
        }
        self.limit_raw_sources(active, crate::mv_core::document::MAX_UNDO_BYTES);
    }

    fn limit_raw_sources(&mut self, active: usize, budget: usize) {
        // These are moved, not cloned, out of evicted indexes. Bound them
        // separately by the same byte limit as the source editor's undo log.
        let mut bytes: usize = self
            .replacements
            .iter()
            .filter_map(|r| r.raw.as_ref())
            .map(String::capacity)
            .sum();
        while bytes > budget {
            let Some(raw) = self
                .replacements
                .iter_mut()
                .rev()
                .filter(|r| r.raw.is_some())
                .max_by_key(|r| r.depth.abs_diff(active))
                .and_then(|r| r.raw.take())
            else {
                break;
            };
            bytes -= raw.capacity();
        }
    }

    fn sync_replacements(&mut self, next: &EditorState, history: bool) {
        let old = undo_depth(&self.state);
        let new = undo_depth(next);
        if !history {
            // A new edit after undo abandons the redo branch. When the
            // history plugin trims a batch of its oldest events, adjust the
            // retained depths by the same amount.
            let dropped = if new < old { old + 1 - new } else { 0 };
            self.replacements.retain_mut(|item| {
                if item.depth > old || item.depth <= dropped {
                    return false;
                }
                item.depth -= dropped;
                true
            });
            return;
        }
        if old.abs_diff(new) != 1 {
            return;
        }
        let depth = old.max(new);
        let Some(boundary) = self
            .replacements
            .iter_mut()
            .find(|item| item.depth == depth)
        else {
            return;
        };
        // The undo event identifies the boundary even when the exact
        // Markdown spelling was evicted or a plugin remapped its nodes.
        std::mem::swap(&mut self.history_marker, &mut boundary.history_marker);
        let (from, to) = if new < old {
            (&boundary.after, &boundary.before)
        } else {
            (&boundary.before, &boundary.after)
        };
        self.cached_markdown = None;
        if self.state.doc() != from || next.doc() != to {
            self.unverified_history = true;
            self.baseline = Baseline::default();
            return;
        }
        if let Some(raw) = boundary.raw.take() {
            boundary.source = Baseline::rebuild(&self.markdown, self.state.schema(), raw)
                .map(|baseline| Box::new(ReplacementSource { baseline, bytes: 0 }));
        }
        let Some(item) = &mut boundary.source else {
            self.unverified_history = true;
            self.baseline = Baseline::default();
            return;
        };
        std::mem::swap(&mut self.baseline, &mut item.baseline);
        std::mem::swap(&mut self.crlf, &mut boundary.crlf);
        item.bytes = baseline_bytes(&item.baseline);
        self.limit_replacements(depth);
    }

    /// Apply a ProseMirror transaction through all active plugins (history, table fix, etc.).
    pub fn apply(&mut self, tr: Transaction) -> bool {
        let doc_changed = tr.doc_changed();
        let is_history = doc_changed && is_history_transaction(&tr);
        let track = doc_changed && !self.replacements.is_empty();
        let history = track && is_history;
        let recording = track && tr.add_to_history();
        let mapping = (doc_changed && !is_history && self.pending_inline_md.is_some())
            .then(|| tr.mapping.clone());
        match self.state.apply(tr) {
            Ok(next) => {
                if history || recording {
                    self.sync_replacements(&next, history);
                }
                self.state = next;
                if doc_changed {
                    // The old version cannot be returned, but can still verify
                    // that the next splice differs in just one isolated block.
                    self.revision += 1;
                    if is_history {
                        self.pending_inline_md = None;
                    } else if let (Some(mapping), Some((from, to))) =
                        (mapping, self.pending_inline_md)
                    {
                        let max = self.state.doc().content().size();
                        let a = mapping.map(from, -1).min(max);
                        let b = mapping.map(to, 1).min(max);
                        self.pending_inline_md = Some((a.min(b), a.max(b)));
                    }
                }
                true
            }
            Err(_) => false,
        }
    }

    /// Execute a ProseMirror command closure against the current state.
    pub fn exec(&mut self, cmd: &BoxCommand) -> bool {
        self.cancel_preedit();
        let mut produced: Vec<Transaction> = Vec::new();
        let handled = cmd(&self.state, Some(&mut |tr| produced.push(tr)));
        if !produced.is_empty() {
            for tr in produced {
                self.apply(tr);
            }
            return true;
        }
        handled
    }

    /// Run a named Tiptap / ProseMirror / TableKit command (e.g. `"toggleBold"`, `"addRowAfter"`).
    pub fn run_command(&mut self, name: &str, args: Value) -> bool {
        let Ok(cmd) = EXTENSIONS.commands().make(name, &args, self.state.schema()) else {
            return false;
        };
        self.exec(&cmd)
    }
    /// Close the current undo group so the next edit starts a fresh undo step.
    pub fn close_history(&mut self) {
        let mut tr = self.state.tr();
        tr.set_meta("closeHistory$", Value::Bool(true));
        let _ = self.apply(tr);
    }

    pub fn undo(&mut self) -> bool {
        self.cancel_preedit();
        let mut produced: Option<Transaction> = None;
        let handled = undo(&self.state, Some(&mut |tr| produced = Some(tr)));
        if let Some(tr) = produced {
            self.apply(tr);
            return true;
        }
        handled
    }

    pub fn redo(&mut self) -> bool {
        self.cancel_preedit();
        let mut produced: Option<Transaction> = None;
        let handled = redo(&self.state, Some(&mut |tr| produced = Some(tr)));
        if let Some(tr) = produced {
            self.apply(tr);
            return true;
        }
        handled
    }
    fn is_doc_empty(doc: &Node) -> bool {
        doc.child_count() == 1
            && doc.child(0).ty().name() == "paragraph"
            && doc.child(0).content().size() == 0
    }

    /// Whether the document is visually empty (single empty paragraph).
    pub fn is_empty(&self) -> bool {
        Self::is_doc_empty(self.state.doc())
    }
}

#[cfg(test)]
mod replacement_tests {
    use super::*;

    #[test]
    fn whole_document_replacements_restore_original_spelling_and_line_endings() {
        let versions = [
            "原稿\r\n\r\n![图|320x240](a.png \"标题\")\r\n",
            "原稿\n\n![图|320x240](b.png \"标题\")\n",
            "原稿\r\n\r\n![图|320](b.png \"标题\")\r\n",
            "更新\n\n![图|420](c.png \"标题\")\n",
        ];
        let mut engine = ProseEngine::from_markdown(versions[0]);
        for source in &versions[1..] {
            assert!(engine.replace_markdown(source));
            assert_eq!(engine.to_markdown(), *source);
        }
        for _ in 0..2 {
            for source in versions[..3].iter().rev() {
                assert!(engine.undo());
                assert_eq!(engine.to_markdown(), *source);
                assert_eq!(engine.crlf, source.contains("\r\n"));
            }
            assert!(!engine.undo());
            for source in &versions[1..] {
                assert!(engine.redo());
                assert_eq!(engine.to_markdown(), *source);
                assert_eq!(engine.crlf, source.contains("\r\n"));
            }
            assert!(!engine.redo());
        }
    }

    #[test]
    fn cancelled_preedit_keeps_replacement_redo_but_typing_starts_a_fresh_branch() {
        let first = "Original\n\n![photo|360](a.png)\n";
        let second = "Updated\n\n![photo|360](b.png)\n";
        let mut engine = ProseEngine::from_markdown(first);
        assert!(engine.replace_markdown(second));
        assert!(engine.undo());
        engine.set_preedit("你");
        engine.cancel_preedit();
        assert!(engine.redo());
        assert_eq!(engine.to_markdown(), second);
        assert!(engine.undo());
        assert!(engine.insert_text("fresh "));
        let typed = engine.to_markdown();
        assert!(typed.contains("fresh "));
        assert!(typed.contains("![photo|360](a.png)"));
        assert!(engine.replacements.is_empty());
        assert!(!engine.redo());
        assert!(engine.replace_markdown("Third\n"));
        assert!(engine.undo());
        assert_eq!(engine.to_markdown(), typed);
        assert!(engine.undo());
        assert_eq!(engine.to_markdown(), first);
    }

    #[test]
    fn evicted_source_undo_restores_the_original_bytes() {
        for original in ["A\r\n", "A", "\r\n", "  \n\t \r\n", "标题\r\n\r\n正文"] {
            let mut engine = ProseEngine::from_markdown(original);
            assert!(engine.replace_markdown("A\n"));
            engine.history_marker = 1;
            engine.replacements[0].source.as_mut().unwrap().bytes = MAX_REPLACEMENT_BYTES + 1;
            assert!(engine.replace_markdown("C"));
            assert!(engine.replacements[0].source.is_none());
            assert!(engine.undo());
            assert_eq!(engine.to_markdown(), "A\n");
            assert!(engine.undo());
            assert_eq!(engine.history_marker, 0);
            assert_eq!(engine.to_markdown(), original);
            assert!(engine.redo());
            assert_eq!(engine.to_markdown(), "A\n");
            assert!(engine.redo());
            assert_eq!(engine.to_markdown(), "C");
            assert!(!engine.unverified_history);
        }
    }

    #[test]
    fn undo_rebuilds_cold_indexes_against_the_pre_edit_source() {
        let mut engine = ProseEngine::from_markdown("original\r\n\r\n![图|320](a.png)\r\n");
        assert!(engine.insert_text("dirty "));
        let dirty = engine.to_markdown();
        for version in 0..=MAX_REPLACEMENTS {
            assert!(engine.replace_markdown(&format!("Restore {version}")));
        }
        for _ in 0..=MAX_REPLACEMENTS {
            assert!(engine.undo());
        }
        assert_eq!(engine.to_markdown(), dirty);
        assert!(engine.undo());
        assert_eq!(engine.to_markdown(), "original\r\n\r\n![图|320](a.png)\r\n");
        assert!(!engine.unverified_history);
    }

    #[test]
    fn exhausted_raw_history_requires_review_even_after_resyncing_the_source() {
        let mut engine = ProseEngine::from_markdown("A\r\n");
        assert!(engine.replace_markdown("A\n"));
        engine.history_marker = 1;
        engine.replacements[0].source.as_mut().unwrap().bytes = MAX_REPLACEMENT_BYTES + 1;
        assert!(engine.replace_markdown("C"));
        engine.limit_raw_sources(2, 0);
        assert!(engine.undo());
        assert!(!engine.unverified_history);
        assert!(engine.undo());
        assert_eq!(engine.history_marker, 0);
        assert!(engine.unverified_history);
        engine.set_markdown("new edit");
        assert!(engine.unverified_history);
    }

    #[test]
    fn undoing_a_restore_preserves_an_empty_source_without_reintroducing_deleted_text() {
        let mut engine = ProseEngine::from_markdown("\r\n");
        assert!(engine.replace_markdown("B"));
        assert!(engine.undo());
        assert_eq!(engine.to_markdown(), "\r\n");
        assert!(engine.redo());
        assert_eq!(engine.to_markdown(), "B");
        engine.select_all();
        assert!(engine.delete_selection());
        assert_eq!(engine.to_markdown(), "");
    }

    #[test]
    fn evicting_a_large_source_cannot_unprotect_a_redone_restore() {
        let mut engine = ProseEngine::from_markdown("A");
        assert!(engine.replace_markdown("B"));
        engine.history_marker = 1; // First restore, then explicitly saved.
        assert!(engine.replace_markdown("C"));
        engine.history_marker = 2; // New, unsaved restore.
        assert!(engine.undo());
        assert_eq!(engine.history_marker, 1);
        // The second undo needs room for B and evicts the cached C spelling.
        let latest = engine.replacements.last_mut().unwrap();
        latest.source.as_mut().unwrap().bytes = MAX_REPLACEMENT_BYTES + 1;
        assert!(engine.undo());
        assert!(engine.replacements.last().unwrap().source.is_none());
        assert_eq!(engine.history_marker, 0);
        assert!(engine.redo());
        assert_eq!(engine.history_marker, 1);
        assert!(engine.redo());
        assert_eq!(engine.to_markdown(), "C");
        assert_eq!(engine.history_marker, 2);
    }

    #[test]
    fn restore_markers_follow_the_undo_branch_past_the_source_cache_limit() {
        let mut engine = ProseEngine::from_markdown("Original");
        for version in 1..=MAX_REPLACEMENTS + 1 {
            assert!(engine.replace_markdown(&format!("Version {version}")));
            // Multiple restores before a save share the first boundary.
            engine.history_marker = 1;
        }
        for _ in 0..MAX_REPLACEMENTS {
            assert!(engine.undo());
            assert_eq!(engine.history_marker, 1);
        }
        assert!(engine.undo());
        assert_eq!(engine.history_marker, 0);
        assert!(engine.redo());
        assert_eq!(engine.history_marker, 1);
        assert!(engine.undo());
        assert!(engine.insert_text("New branch"));
        assert!(!engine.redo());
        assert!(engine.undo());
        assert!(engine.redo());
        assert_eq!(engine.history_marker, 0);
    }

    #[test]
    fn restore_markers_follow_history_when_the_oldest_events_are_trimmed() {
        let mut engine = ProseEngine::from_markdown("Original");
        let total = 160;
        for version in 1..=total {
            assert!(engine.replace_markdown(&format!("Version {version}")));
            engine.history_marker = version;
        }
        let retained = undo_depth(&engine.state) as u64;
        assert!(retained > 0 && retained < total);
        for version in (total - retained..total).rev() {
            assert!(engine.undo());
            assert_eq!(engine.history_marker, version);
        }
        assert!(!engine.undo());
        for version in total - retained + 1..=total {
            assert!(engine.redo());
            assert_eq!(engine.history_marker, version);
        }
        assert!(!engine.redo());
    }

    #[test]
    fn checkpoints_are_bounded_and_never_reused_after_load_errors_or_reopening() {
        let mut engine = ProseEngine::from_markdown("start");
        for version in 0..MAX_REPLACEMENTS + 2 {
            assert!(engine.replace_markdown(&format!("Version {version}\n")));
        }
        let cached = |engine: &ProseEngine| {
            engine
                .replacements
                .iter()
                .filter(|r| r.source.is_some())
                .count()
        };
        assert_eq!(cached(&engine), MAX_REPLACEMENTS);
        // Simulate an over-budget last document without allocating a huge
        // string on every test run. Its immediate undo is still retained.
        let entry = engine.replacements.last_mut().unwrap();
        entry.source.as_mut().unwrap().bytes = MAX_REPLACEMENT_BYTES + 1;
        let active = entry.depth;
        engine.limit_replacements(active);
        assert_eq!(cached(&engine), 1);
        assert!(engine.undo());
        assert_eq!(
            engine.to_markdown(),
            format!("Version {MAX_REPLACEMENTS}\n")
        );
        engine.set_markdown("New file");
        assert!(engine.replacements.is_empty());
        assert!(!engine.redo());
        engine.load_error = Some("unavailable visual state".into());
        assert!(!engine.replace_markdown("Now supported"));
        assert_eq!(engine.to_markdown(), "Now supported");
        assert!(!engine.undo());
    }
}
