//! Core GPUI `Writer` entity bridging the visual ProseMirror canvas and virtualized Source Mode.

mod actions;
mod blocks_catalog;
mod commands;
mod dropped_images;
mod folding;
mod image_resize;
mod ime;
mod navigation;
mod render;
mod source_surface;

#[cfg(test)]
mod tests;

pub use actions::*;
pub use blocks_catalog::*;
pub(super) use dropped_images::UploadAnchor;
pub(super) use image_resize::{ImageCorner, ImageResize};

use crate::desktop::theme::Palette;
use crate::mv_core::document::Selection;
use crate::mv_core::editing::Editor;
use crate::mv_core::markdown::Block;
use gpui_kit::{prelude::*, *};
use std::{cell::RefCell, ops::Range, rc::Rc};

/// Persisted sentinel value in `Preferences::column` representing Full-Width ("通栏") mode.
pub(crate) const COLUMN_FULL_SENTINEL: f32 = 960.0;

/// Horizontal space for this frame. ScrollHandle bounds are only updated in prepaint.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct WriterViewport {
    width: f32,
    center_offset: f32,
}

impl WriterViewport {
    pub(super) fn new(window_width: f32, left: f32, right: f32) -> Self {
        Self {
            width: (window_width - left - right).max(0.0),
            center_offset: (left - right) * 0.5,
        }
    }

    /// Keep the column at the window center until a dock needs the space.
    fn column_shift(self, max_box_width: Option<f32>) -> f32 {
        let Some(box_width) = max_box_width else {
            return 0.0;
        };
        let limit = ((self.width - box_width) * 0.5 - 16.0).max(0.0);
        self.center_offset.clamp(-limit, limit)
    }
}

// Insert + drag + fold controls, the two 1px gaps and 10px of space before text.
pub(super) const PROSE_GUTTER_WIDTH: f32 = 21. + 21. + 20. + 2. + 10.;

/// Compute `(max_box_w, pad_left, pad_right)` for the writing canvas given the
/// configured column tier, canvas mode, and available scroll viewport width.
///
/// - `column >= 960` ("通栏") removes the fixed width cap so the column fills the
///   available canvas width on both 13" laptops and wide desktop monitors.
/// - Constrained tiers (`640` / `760` / `880`) keep symmetric optical margins on
///   wide canvases and gracefully trim right-side slack on tighter viewports so
///   `宽栏` stays distinct from `通栏` on 13" screens.
pub(crate) fn resolve_column_layout(
    column: f32,
    is_prose_canvas: bool,
    avail_w: f32,
) -> (Option<f32>, f32, f32) {
    let is_full = column >= COLUMN_FULL_SENTINEL - 0.5;
    // On narrow panes, give space back to the document while keeping all
    // three block actions clickable. Vary continuously as the divider moves.
    let compact = if avail_w > 1. {
        ((760. - avail_w) / 240.).clamp(0., 1.)
    } else {
        0.
    };
    if is_prose_canvas {
        let left = 12. - 8. * compact;
        let min_right = 36. - 12. * compact;
        let text_start = left + PROSE_GUTTER_WIDTH;
        if is_full {
            (None, left, min_right)
        } else {
            let right = if avail_w > 1. {
                (avail_w - column - text_start).clamp(min_right, text_start)
            } else {
                text_start
            };
            (Some(column + text_start + right), left, right)
        }
    } else {
        let normal_pad = if is_full { 36. } else { 48. };
        let pad = normal_pad - (normal_pad - 20.) * compact;
        ((!is_full).then_some(column + pad * 2.), pad, pad)
    }
}

/// Effective inner prose text width (in DIP) available for images and height estimates.
pub(crate) fn effective_prose_column(column: f32, avail_w: f32) -> f32 {
    let (max_box_w, pad_left, pad_right) = resolve_column_layout(column, true, avail_w);
    let overhead = pad_left + PROSE_GUTTER_WIDTH + pad_right;
    if avail_w > 1.0 {
        let box_w = max_box_w.map_or(avail_w, |cap| cap.min(avail_w));
        (box_w - overhead).max(180.0)
    } else if max_box_w.is_none() {
        COLUMN_FULL_SENTINEL
    } else {
        column.max(180.0)
    }
}

/// After widening the column, the old offset can be past the new end of the
/// document. Limit the virtual range for this layout pass without moving the
/// actual scrollbar or revealing the caret.
pub(super) fn reflow_window_top(scroll_y: f32, content_h: f32, view_h: f32) -> f32 {
    scroll_y.min((content_h - view_h).max(0.0))
}

/// Content displayed inside MarkType's unified visual-block Lightbox modal.
#[derive(Clone, Debug, PartialEq)]
pub enum LightboxContent {
    Image {
        path: std::path::PathBuf,
        caption: String,
        url: String,
    },
    Mermaid {
        source: String,
        node_pos: usize,
    },
    Math {
        source: String,
        node_pos: usize,
    },
}

/// Keep only the first token line and strip fence-breaking backticks.
pub fn sanitize_code_language(raw: &str) -> String {
    raw.split(['\r', '\n', '`'])
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

pub enum Changed {
    Text,
    Selection,
    Code {
        node_pos: usize,
        anchor: Point<Pixels>,
    },
    SetCodeWrap(bool),
    Link,
    OpenTarget(String),
    ContextMenu(Point<Pixels>),
    PasteImage(std::sync::Arc<crate::desktop::media::ImagePayload>),
    PasteImageFiles(Vec<std::path::PathBuf>),
    PickImage,
    EditImage(usize),
    Lightbox(LightboxContent),
    EnterWriteMode,
    ReadOnlyHint,
}
impl EventEmitter<Changed> for Writer {}

#[derive(Clone, Copy)]
pub(in crate::desktop) struct ScrollAnim {
    pub(in crate::desktop) start_y: f32,
    pub(in crate::desktop) target_y: f32,
    pub(in crate::desktop) started_at: std::time::Instant,
    pub(in crate::desktop) duration: std::time::Duration,
}

/// Above this line count in Source Mode (`Ctrl+Shift+M`), `WriterElement` activates
/// viewport virtualization so only lines inside the visible window + overscan are shaped.
const SOURCE_VIRTUALIZE_THRESHOLD: usize = 300;
const SOURCE_HEIGHT_GROUP: usize = 128;

#[derive(Default)]
struct SourceVirtualState {
    line_heights: Vec<f32>,
    group_heights: Vec<f64>,
    cached_metrics: (f32, f32),
    total_lines: usize,
    last_virtual_scroll_y: f32,
}

impl SourceVirtualState {
    fn is_virtualized(&self) -> bool {
        self.total_lines > SOURCE_VIRTUALIZE_THRESHOLD
    }

    fn reconcile(
        &mut self,
        metrics: (f32, f32),
        total_lines: usize,
        estimate: impl Fn(usize) -> f32,
    ) {
        self.total_lines = total_lines;
        if self.cached_metrics != metrics {
            self.cached_metrics = metrics;
            self.line_heights.clear();
        }
        if self.line_heights.len() != total_lines {
            self.line_heights.truncate(total_lines);
            self.line_heights
                .extend((self.line_heights.len()..total_lines).map(estimate));
            self.group_heights = self
                .line_heights
                .chunks(SOURCE_HEIGHT_GROUP)
                .map(|group| group.iter().copied().map(f64::from).sum())
                .collect();
        }
    }

    fn measure(&mut self, line: usize, height: f32) {
        let previous = std::mem::replace(&mut self.line_heights[line], height);
        self.group_heights[line / SOURCE_HEIGHT_GROUP] += f64::from(height) - f64::from(previous);
    }

    fn line_y(&self, line: usize) -> f32 {
        let before = line / SOURCE_HEIGHT_GROUP;
        let groups = self.group_heights[..before].iter().sum::<f64>();
        let tail = self.line_heights[before * SOURCE_HEIGHT_GROUP..line]
            .iter()
            .copied()
            .map(f64::from)
            .sum::<f64>();
        (groups + tail) as f32
    }
}

type Headings = Rc<[(usize, u8, String)]>;
type CachedHeadings = (u64, bool, Headings);

/// The document can be parsed before a window-bound Writer is created.
pub(super) struct PreparedDocument {
    pub(super) source: String,
    pub(super) prose: crate::prose_engine::ProseEngine,
    summary: Option<DocumentSummary>,
}

struct DocumentSummary {
    metrics: crate::mv_core::document::DocumentMetrics,
    headings: Vec<(usize, u8, String)>,
}

impl PreparedDocument {
    pub(super) fn new(source: String) -> Self {
        Self {
            prose: crate::prose_engine::ProseEngine::from_markdown(&source),
            source,
            summary: None,
        }
    }

    /// Populate the first frame's caches on the file worker. Session restore
    /// can still defer this work until a tab first becomes visible.
    pub(super) fn prepare_summary(&mut self) {
        self.summary = Some(DocumentSummary {
            metrics: crate::mv_core::document::DocumentMetrics::measure(&self.source),
            headings: self.prose.headings(),
        });
    }
}

fn source_line_col(editor: &Editor) -> (usize, usize) {
    let source = editor.document.source();
    let head = editor.document.selection().head;
    let head = crate::mv_core::editing::line_content_end(source, head);
    let starts = editor.document.line_starts();
    let line = starts.partition_point(|&start| start <= head);
    let col = source[starts[line - 1]..head].chars().count() + 1;
    (line, col)
}

/// A rendered image, formula or Mermaid card belongs to exactly one document
/// revision. Undo or a reload can put unrelated content at the same position.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop) struct CardTarget {
    position: usize,
    revision: u64,
}

impl CardTarget {
    fn new(prose: &crate::prose_engine::ProseEngine, position: usize) -> Self {
        Self {
            position,
            revision: prose.revision(),
        }
    }

    pub(in crate::desktop) fn resolve(
        self,
        prose: &crate::prose_engine::ProseEngine,
    ) -> Option<usize> {
        (self.revision == prose.revision()).then_some(self.position)
    }
}

pub struct Writer {
    pub editor: Editor,
    pub prose: crate::prose_engine::ProseEngine,
    synced_prose_revision: u64,
    synced_doc_revision: u64,
    pub(super) edit_epoch: u64,
    pub palette: Palette,
    pub prose_size: f32,
    pub line_height_ratio: f32,
    pub code_size: f32,
    pub code_wrap: bool,
    pub hide_syntax_markers: bool,
    pub column: f32,
    pub(super) viewport: WriterViewport,
    pub table_auto_width: bool,
    pub read_only: bool,
    pub serif: bool,
    pub prose_font: crate::desktop::theme::ProseFontPreset,
    pub prose_font_family: String,
    pub code_font_family: String,
    pub auto_pairs: bool,
    pub smart_paste: bool,
    pub tab_size: u8,
    pub paragraph_focus: bool,
    pub typewriter: bool,
    pub base_dir: Option<std::path::PathBuf>,
    /// An undo before first save can leave images in the recovery directory
    /// until redo restores the link and a subsequent save copies the image.
    pub draft_images_dir: Option<std::path::PathBuf>,
    pub draft_assets: Vec<String>,
    pub image_cache: crate::desktop::media::RemoteImageCache,
    pub load_remote_images: bool,
    pub english: bool,
    pub input_blocked: bool,
    pub search_highlights: std::sync::Arc<Vec<Range<usize>>>,
    pub active_search_match: Option<Range<usize>>,
    focus: FocusHandle,
    pub(in crate::desktop) scroll: ScrollHandle,
    layout: Vec<Row>,
    pub(in crate::desktop) prose_layout: Rc<RefCell<crate::desktop::prose_view::ProseLayout>>,
    source_virtual: Rc<RefCell<SourceVirtualState>>,
    pub(in crate::desktop) hovered_block: Option<usize>,
    pub(in crate::desktop) selected_card: Option<CardTarget>,
    pub(in crate::desktop) image_resize: Option<ImageResize>,
    pub(in crate::desktop) block_select_all_armed: bool,

    cached_headings: RefCell<Option<CachedHeadings>>,
    pub(in crate::desktop) block_drag: Option<crate::desktop::prose_view::BlockDrag>,
    pub(in crate::desktop) text_color_picker:
        Option<Entity<gpui_kit::component::color_picker::ColorPickerState>>,
    pub(in crate::desktop) bg_color_picker:
        Option<Entity<gpui_kit::component::color_picker::ColorPickerState>>,
    pub(in crate::desktop) bubble_color_open: bool,
    _color_picker_subs: Vec<Subscription>,
    pub(in crate::desktop) prose_overlay_dirty: bool,
    pub(in crate::desktop) hovered_link: bool,
    pub(in crate::desktop) link_popover_dismissed_at: Option<usize>,
    pub(in crate::desktop) link_clicked_at: Option<usize>,
    pub(in crate::desktop) copied_link: Option<(String, std::time::Instant)>,
    bounds: Bounds<Pixels>,
    pub(in crate::desktop) dragging: bool,
    pub(in crate::desktop) drag_anchor: Option<usize>,
    pub(in crate::desktop) suppress_bubble: bool,
    pub(in crate::desktop) reveal: bool,
    pub(in crate::desktop) jump_to_top: bool,
    pub(in crate::desktop) scroll_anim: Option<ScrollAnim>,
    pub(in crate::desktop) heading_flash: Option<(usize, std::time::Instant)>,
    pub(in crate::desktop) folds: folding::SectionFolds,
    saved_fold_keys: Vec<(u8, String, usize)>,
    preferred_x: Option<Pixels>,
    pub(in crate::desktop) slash: Option<usize>,
    pub(in crate::desktop) wiki_targets: std::sync::Arc<Vec<(String, String)>>,
    pub(in crate::desktop) wiki_suggest: Option<usize>,
    pub(in crate::desktop) table_picker: bool,
    pub(in crate::desktop) slash_table_dims: (usize, usize),
    slash_scroll: ScrollHandle,
    slash_resume: bool,
    pub(in crate::desktop) blink_on: bool,
    pub(in crate::desktop) caret_placed: bool,
    pub(in crate::desktop) caret_downstream: bool,
    last_typing: Option<(std::time::Instant, u64, usize)>,
    pub(in crate::desktop) copied_code: Option<(usize, std::time::Instant)>,
    pub(in crate::desktop) highlights: crate::desktop::highlight::Highlights,
}

#[derive(Clone)]
struct Row {
    range: Range<usize>,
    shape: Rc<WrappedLine>,
    origin: Point<Pixels>,
    height: Pixels,
    line_height: Pixels,
    font_size: Pixels,
    block: Block,
    marker: Option<Rc<WrappedLine>>,
    width: Pixels,
    thematic_break: bool,
    table_index: Option<usize>,
    image_index: Option<usize>,
    line_no: Option<usize>,
}

// Only line endings can change between snapshot_markdown and a successful save.
// Keep the selection in the same lines, including backwards selections.
fn apply_saved_line_endings(editor: &mut Editor, saved: &str) -> bool {
    let old = editor.document.source();
    if old == saved || editor.marked_range().is_some() {
        return false;
    }
    let remap = |at: usize| {
        let prefix = &old[..at];
        let line = prefix.matches('\n').count();
        let col = prefix.rsplit('\n').next().unwrap_or_default().len();
        let start = if line == 0 {
            0
        } else {
            saved
                .match_indices('\n')
                .nth(line - 1)
                .map_or(saved.len(), |(i, _)| i + 1)
        };
        let end = saved[start..].find('\n').map_or(saved.len(), |i| start + i);
        (start + col).min(end)
    };
    let selection = editor.document.selection();
    let after = Selection {
        anchor: remap(selection.anchor),
        head: remap(selection.head),
    };
    if !matches!(
        editor
            .document
            .replace_and_select(0..old.len(), saved, after),
        Ok(true)
    ) {
        return false;
    }
    editor.reproject();
    true
}

fn accept_saved_text(
    editor: &mut Editor,
    prose: &mut crate::prose_engine::ProseEngine,
    synced_doc_revision: &mut u64,
    saved: &str,
) -> bool {
    if prose.preedit().is_some() || !apply_saved_line_endings(editor, saved) {
        return false;
    }
    // Source mode can have edits that the prose document hasn't seen.
    // Leave its revision untouched so switching views reparses the source.
    if !editor.source_mode() {
        prose.sync_line_endings_from_source(saved);
        *synced_doc_revision = editor.document.revision();
    }
    true
}

fn restore_cursor(
    editor: &mut Editor,
    prose: &mut crate::prose_engine::ProseEngine,
    cursor: usize,
) {
    if editor.source_mode() {
        let byte = crate::document::clamp_to_char_boundary(editor.document.source(), cursor);
        let _ = editor.select(Selection::caret(byte));
    } else {
        // ProseMirror positions include node boundaries and UTF-16 code units.
        prose.set_text_selection(cursor, cursor);
    }
}

/// Project the latest selection through visible UTF-8 text. Prose positions
/// count UTF-16 units plus node boundaries. Only carry a range across when
/// both views agree on its contents, otherwise keep a single nearby caret.
fn transfer_view_selection(editor: &mut Editor, prose: &mut crate::prose_engine::ProseEngine) {
    let to_source = editor.source_mode();
    let projection = editor.projection();
    let visible = projection.text();
    let original = editor.document.selection();
    let selection = if to_source {
        Selection {
            anchor: prose.selection().anchor(),
            head: prose.selection().head(),
        }
    } else {
        editor.selection()
    };
    let mut mapped = [None, None];
    let mut fallback = if to_source {
        0
    } else {
        crate::rich_editor::state::Selection::at_start(prose.doc()).head()
    };
    let mut offset = 0;
    let mut certain = true;
    prose.for_each_visual_text(None, &mut |text, pos| {
        if offset > visible.len() || mapped.iter().all(Option::is_some) {
            return;
        }
        // Match runs in document order, including identical paragraphs.
        let Some(gap) = visible[offset..].find(text) else {
            offset = visible.len().saturating_add(1);
            certain = false;
            return;
        };
        let start = offset + gap;
        certain &= visible[offset..start].trim().is_empty();
        offset = start + text.len();
        let end = pos + text.encode_utf16().count();
        for (target, result) in [selection.anchor, selection.head]
            .into_iter()
            .zip(&mut mapped)
        {
            if to_source && (pos..=end).contains(&target) {
                *result = Some(
                    start + crate::mv_core::document::utf16_to_byte(text, target - pos, false),
                );
            } else if !to_source && (start..=offset).contains(&target) {
                *result = Some(pos + text[..target - start].encode_utf16().count());
            }
        }
        if to_source && selection.head >= end {
            fallback = offset;
        } else if !to_source && selection.head >= offset {
            fallback = end;
        }
    });
    let head = mapped[1].unwrap_or(fallback);
    let anchor = mapped[0]
        .filter(|_| certain && mapped[1].is_some())
        .unwrap_or(head);
    let target = Selection { anchor, head };
    if to_source {
        let caret = projection.source_offset(head).unwrap_or(0);
        let start = projection
            .source_offset(target.range().start)
            .unwrap_or(caret);
        let range = start..start + target.range().len();
        let raw = if editor.document.source().get(range.clone()) == Some(&visible[target.range()]) {
            if anchor <= head {
                Selection {
                    anchor: range.start,
                    head: range.end,
                }
            } else {
                Selection {
                    anchor: range.end,
                    head: range.start,
                }
            }
        } else {
            Selection::caret(caret)
        };
        let _ = editor.select(raw);
    } else {
        let exact = editor.document.source()[original.range()] == visible[selection.range()];
        prose.set_text_selection(if exact { anchor } else { head }, head);
    }
}

impl Writer {
    pub(super) fn prose_column_width(&self) -> f32 {
        effective_prose_column(self.column, self.viewport.width)
    }

    pub fn new(source: impl Into<String>, palette: Palette, cx: &mut Context<Self>) -> Self {
        Self::from_document(PreparedDocument::new(source.into()), palette, cx)
    }

    pub(super) fn from_document(
        document: PreparedDocument,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Self {
        let PreparedDocument {
            source,
            prose,
            summary,
        } = document;
        let start_empty = source.is_empty();
        let editor = Editor::new(source);
        let synced_prose_revision = prose.revision();
        if let Some(summary) = summary.as_ref() {
            editor.document.seed_metrics(summary.metrics);
        }
        let cached_headings = summary.map(|s| (synced_prose_revision, true, s.headings.into()));
        let mut writer = Self {
            editor,
            prose,
            synced_prose_revision,
            synced_doc_revision: 0,
            edit_epoch: 0,
            palette,
            prose_size: 16.,
            line_height_ratio: 1.68,
            code_size: 14.,
            code_wrap: false,
            hide_syntax_markers: false,
            column: 720.,
            viewport: WriterViewport::default(),
            table_auto_width: true,
            read_only: false,
            serif: false,
            prose_font: crate::desktop::theme::ProseFontPreset::System,
            prose_font_family: String::new(),
            code_font_family: String::new(),
            auto_pairs: true,
            smart_paste: true,
            tab_size: 2,
            paragraph_focus: false,
            typewriter: false,
            base_dir: None,
            draft_images_dir: None,
            draft_assets: Vec::new(),
            image_cache: crate::desktop::media::RemoteImageCache::new(false),
            load_remote_images: false,
            english: false,
            input_blocked: false,
            search_highlights: Default::default(),
            active_search_match: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            layout: vec![],
            prose_layout: Rc::new(RefCell::new(
                crate::desktop::prose_view::ProseLayout::default(),
            )),
            source_virtual: Rc::new(RefCell::new(SourceVirtualState::default())),
            hovered_block: None,
            selected_card: None,
            image_resize: None,
            block_select_all_armed: false,

            cached_headings: RefCell::new(cached_headings),
            block_drag: None,
            text_color_picker: None,
            bg_color_picker: None,
            bubble_color_open: false,
            _color_picker_subs: Vec::new(),
            prose_overlay_dirty: false,
            hovered_link: false,
            link_popover_dismissed_at: None,
            link_clicked_at: None,
            copied_link: None,
            bounds: Bounds::default(),
            dragging: false,
            drag_anchor: None,
            suppress_bubble: false,
            reveal: false,
            jump_to_top: false,
            scroll_anim: None,
            heading_flash: None,
            folds: Default::default(),
            saved_fold_keys: Vec::new(),
            preferred_x: None,
            slash: None,
            wiki_targets: std::sync::Arc::default(),
            wiki_suggest: None,
            table_picker: false,
            slash_table_dims: (3, 3),
            slash_scroll: ScrollHandle::new(),
            slash_resume: false,
            blink_on: true,
            caret_placed: start_empty,
            caret_downstream: true,
            last_typing: None,
            copied_code: None,
            highlights: Default::default(),
        };
        if writer.prose.load_error().is_some() {
            writer.editor.set_source_mode(true);
        }
        writer
    }
    pub(in crate::desktop) fn card_target(&self, position: usize) -> CardTarget {
        CardTarget::new(&self.prose, position)
    }

    pub(in crate::desktop) fn selected_card_pos(&self) -> Option<usize> {
        self.selected_card?.resolve(&self.prose)
    }

    fn take_selected_card(&mut self) -> Option<usize> {
        self.selected_card.take()?.resolve(&self.prose)
    }

    pub fn is_prose_mode(&self) -> bool {
        !self.read_only && !self.editor.source_mode()
    }
    /// True for both Visual Writing AND Preview (Reader) modes, which share
    /// one unified `prose_view` rendering engine for zero-jump mode switching.
    pub fn uses_prose_canvas(&self) -> bool {
        !self.editor.source_mode()
    }

    /// Updated by the document in the same transaction as the text change.
    pub(in crate::desktop) fn document_stats_and_crlf(
        &self,
    ) -> (crate::mv_core::document::DocumentStats, bool) {
        self.editor.document.stats_and_crlf()
    }

    /// The two editors have independent revisions, notably during IME composition.
    /// Share a single heading list across the workbench and the command palette.
    pub(in crate::desktop) fn cached_headings(&self) -> Headings {
        let is_prose = self.uses_prose_canvas();
        let rev = if is_prose {
            self.prose.revision()
        } else {
            self.editor.document.revision()
        };
        if let Some((cached_rev, cached_prose, ref headings)) = *self.cached_headings.borrow()
            && cached_rev == rev
            && cached_prose == is_prose
        {
            return headings.clone();
        }
        let headings: Headings = if is_prose {
            self.prose.headings()
        } else {
            crate::mv_core::projection::source_headings(self.editor.document.source())
        }
        .into();
        *self.cached_headings.borrow_mut() = Some((rev, is_prose, headings.clone()));
        headings
    }
    pub(in crate::desktop) fn focus_handle_clone(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(in crate::desktop) fn blink_caret(&mut self, window: &mut Window) {
        if !self.read_only
            && !self.input_blocked
            && self.caret_placed
            && self.focus.is_focused(window)
            && !self.has_selection()
        {
            self.blink_on = !self.blink_on;
            window.refresh();
        }
    }

    pub fn sync_from_source(&mut self) {
        self.image_resize = None;
        self.selected_card = None;
        self.prose.set_markdown(self.editor.document.source());
        self.prose.history_marker = self.editor.document.history_marker;
        self.synced_prose_revision = self.prose.revision();
        self.synced_doc_revision = self.editor.document.revision();
        if self.prose.load_error().is_some() {
            self.editor.set_source_mode(true);
        }
        self.prose_overlay_dirty = true;
    }
    pub fn replace_prose_from_source(&mut self) {
        self.image_resize = None;
        self.selected_card = None;
        self.prose.replace_markdown(self.editor.document.source());
        self.prose.history_marker = self.editor.document.history_marker;
        self.synced_prose_revision = self.prose.revision();
        self.synced_doc_revision = self.editor.document.revision();
        if self.prose.load_error().is_some() {
            self.editor.set_source_mode(true);
        }
        self.prose_overlay_dirty = true;
    }
    fn sync_prose_to_editor(&mut self) {
        if self.prose.load_error().is_some()
            || self.prose.preedit().is_some()
            || self.prose.revision() == self.synced_prose_revision
        {
            return;
        }
        self.synced_prose_revision = self.prose.revision();
        let md = self.prose.markdown();
        if md != self.editor.document.source() {
            let (start, old_end, new_end) =
                crate::mv_core::document::changed_span(self.editor.document.source(), md);
            self.editor.cancel_composition();
            let _ = self
                .editor
                .document
                .replace(start..old_end, &md[start..new_end]);
            self.editor.reproject();
        }
        // A visual undo may cross a history restore. Its source edit needs
        // the same marker so a later mode switch preserves the boundary.
        self.editor.document.history_marker = self.prose.history_marker;
        self.synced_doc_revision = self.editor.document.revision();
    }
    pub(in crate::desktop) fn after_prose_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.caret_placed = true;
        self.sync_prose_to_editor();
        if !self.prose.selection().empty() || self.slash.is_some() {
            self.prose_overlay_dirty = true;
        }
        self.changed(window, cx);
    }
    pub(in crate::desktop) fn prose_cmd(
        &mut self,
        name: &str,
        args: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read_only && self.prose.run_command(name, args) {
            self.after_prose_edit(window, cx);
        }
        self.focus(window, cx);
    }

    pub(in crate::desktop) fn sync_color_pickers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parse_hsla = |hex: &str| -> Option<Hsla> {
            crate::desktop::prose_view::parse_hex_rgb(hex).map(|value| rgb(value).into())
        };
        let fg = self
            .prose
            .active_text_style_attr("color")
            .as_deref()
            .and_then(parse_hsla);
        let bg = self
            .prose
            .active_text_style_attr("backgroundColor")
            .as_deref()
            .and_then(parse_hsla);
        if let Some(picker) = &self.text_color_picker {
            picker.update(cx, |st, c| match fg {
                Some(col) => st.set_value(col, window, c),
                None => st.clear_value(window, c),
            });
        }
        if let Some(picker) = &self.bg_color_picker {
            picker.update(cx, |st, c| match bg {
                Some(col) => st.set_value(col, window, c),
                None => st.clear_value(window, c),
            });
        }
    }

    pub(in crate::desktop) fn prose_set_text_style_color(
        &mut self,
        attr: &str,
        hex: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read_only && self.prose.set_text_style_color(attr, hex) {
            self.after_prose_edit(window, cx);
        }
        self.sync_color_pickers(window, cx);
        self.focus(window, cx);
    }

    pub(in crate::desktop) fn prose_reset_text_style_colors(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read_only {
            let _ = self
                .prose
                .run_command("unsetTextStyle", serde_json::Value::Null);
            self.after_prose_edit(window, cx);
        }
        self.sync_color_pickers(window, cx);
        self.focus(window, cx);
    }

    pub(in crate::desktop) fn prose_toggle_inline_math(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.read_only && self.prose.toggle_inline_math() {
            self.after_prose_edit(window, cx);
        }
        self.focus(window, cx);
    }

    pub(in crate::desktop) fn ensure_color_pickers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::color_picker::{ColorPickerEvent, ColorPickerState};

        if self.text_color_picker.is_some() {
            return;
        }
        let hsla_to_hex = |color: Hsla| {
            let rgba = Rgba::from(color);
            let ch = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
            format!("#{:02X}{:02X}{:02X}", ch(rgba.r), ch(rgba.g), ch(rgba.b))
        };
        let fg_state = cx.new(|c| ColorPickerState::new(window, c));
        let bg_state = cx.new(|c| ColorPickerState::new(window, c));
        let fg_sub = cx.subscribe_in(
            &fg_state,
            window,
            move |s, _, ev: &ColorPickerEvent, w, c| {
                let ColorPickerEvent::Change(color) = ev;
                let hex = color.map(hsla_to_hex);
                s.prose_set_text_style_color("color", hex.as_deref(), w, c);
            },
        );
        let bg_sub = cx.subscribe_in(
            &bg_state,
            window,
            move |s, _, ev: &ColorPickerEvent, w, c| {
                let ColorPickerEvent::Change(color) = ev;
                let hex = color.map(hsla_to_hex);
                s.prose_set_text_style_color("backgroundColor", hex.as_deref(), w, c);
            },
        );
        self.text_color_picker = Some(fg_state);
        self.bg_color_picker = Some(bg_state);
        self._color_picker_subs.push(fg_sub);
        self._color_picker_subs.push(bg_sub);
    }
    pub(in crate::desktop) fn request_remote_image(
        &mut self,
        url: String,
        force_retry: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.image_cache.begin_fetch(&url, force_retry) {
            return;
        }
        let cache = self.image_cache.clone();
        let worker = cx
            .background_executor()
            .spawn(async move { cache.fetch_blocking(&url) });
        cx.spawn(async move |this, cx| {
            let _ = worker.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }
    pub fn cancel_composition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_active = self.editor.marked_range().is_some()
            || self.prose.preedit().is_some()
            || self.slash.is_some()
            || self.slash_resume;
        self.editor.cancel_composition();
        self.prose.cancel_preedit();
        self.slash = None;
        self.wiki_suggest = None;
        self.slash_resume = false;
        if had_active {
            self.changed(window, cx);
        }
    }
    pub(in crate::desktop) fn active_prose_pos(&self) -> usize {
        if self.scroll_anim.is_some() {
            return self.prose.selection().head();
        }
        let sel = self.prose.selection();
        let doc_size = self.prose.doc().content().size();
        let is_all_selected =
            !sel.empty() && sel.from() <= 1 && sel.to() >= doc_size.saturating_sub(1);
        if (self.read_only || is_all_selected) && self.uses_prose_canvas() {
            let scrolled = f32::from(-self.scroll.offset().y);
            if scrolled > 2.0 {
                let viewport_top = self.scroll.bounds().top() + px(96.);
                let layout = self.prose_layout.borrow();
                if let Some(block) = layout
                    .blocks
                    .iter()
                    .rev()
                    .find(|b| b.bounds.top() <= viewport_top)
                {
                    return block.content_start;
                }
            }
            if is_all_selected {
                return 0;
            }
        }
        sel.head()
    }
    pub(in crate::desktop) fn start_smooth_scroll(
        &mut self,
        target_y: f32,
        cx: &mut Context<Self>,
    ) {
        let max_y = f32::from(self.scroll.max_offset().y).abs();
        let target_y = target_y.clamp(0.0, max_y);
        let start_y = f32::from(-self.scroll.offset().y).clamp(0.0, max_y);
        let dist = (target_y - start_y).abs();
        if cx.reduce_motion() || dist < 1.5 {
            self.scroll_anim = None;
            self.scroll.set_offset(point(px(0.), px(-target_y)));
            cx.notify();
            return;
        }
        let ms = (200.0 + (dist / 800.0).sqrt() * 160.0).clamp(200.0, 380.0);
        self.scroll_anim = Some(ScrollAnim {
            start_y,
            target_y,
            started_at: cx.background_executor().now(),
            duration: std::time::Duration::from_secs_f32(ms / 1000.0),
        });
        cx.notify();
    }
    pub(in crate::desktop) fn jump_to_heading(
        &mut self,
        pos: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.uses_prose_canvas() {
            let caret_pos = self.prose.textblock_end(pos);
            self.prose.set_text_selection(caret_pos, caret_pos);
            if !cx.reduce_motion() {
                self.heading_flash = Some((pos, cx.background_executor().now()));
            }
            if self.folds.reveal(caret_pos, caret_pos) {
                // Geometry for a hidden block is stale until the next layout.
                self.scroll_anim = None;
                self.jump_to_top = true;
                self.reveal = true;
                cx.emit(Changed::Selection);
                cx.notify();
                return;
            }
            let caret = self
                .prose_layout
                .borrow()
                .caret_bounds(pos)
                .or_else(|| self.prose_layout.borrow().caret_bounds(caret_pos));
            if let Some(caret) = caret {
                let viewport = self.scroll.bounds();
                let current_offset = self.scroll.offset();
                let caret_content_y = f32::from(caret.top() - viewport.top() - current_offset.y);
                let target_y = (caret_content_y - 36.0).max(0.0);
                self.jump_to_top = false;
                self.reveal = false;
                self.start_smooth_scroll(target_y, cx);
            } else {
                // On virtualized large documents, immediately jump to the target block's
                // estimated offset so it enters the rendered viewport on the next frame.
                if self.folds.is_empty()
                    && let Some(target_block) = self.prose.top_block_index_at(pos)
                    && let Some(est_y) = self
                        .prose_layout
                        .borrow()
                        .estimated_y_for_block(target_block)
                {
                    self.scroll
                        .set_offset(point(px(0.), px(-(est_y - 36.0).max(0.0))));
                }
                self.jump_to_top = true;
                self.reveal = true;
                cx.notify();
            }
            cx.emit(Changed::Selection);
        } else {
            let end_pos = self
                .editor
                .projection()
                .lines()
                .iter()
                .find(|l| l.content.start <= pos && pos <= l.content.end)
                .map(|l| l.content.end)
                .unwrap_or(pos);
            self.select_source(end_pos..end_pos, window, cx);
            let row_origin_y = self
                .layout
                .iter()
                .find(|r| r.range.start <= pos && pos <= r.range.end)
                .map(|r| r.origin.y);
            if let Some(origin_y) = row_origin_y {
                let viewport = self.scroll.bounds();
                let current_offset = self.scroll.offset();
                let row_content_y = f32::from(origin_y - viewport.top() - current_offset.y);
                let target_y = (row_content_y - 36.0).max(0.0);
                self.reveal = false;
                self.start_smooth_scroll(target_y, cx);
            }
        }
    }
    pub(in crate::desktop) fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.blink_on = true;
        self.block_select_all_armed = false;
        self.reveal = self.caret_placed;
        self.preferred_x = None;
        if self.editor.marked_range().is_some() || self.prose.preedit().is_some() {
            self.slash = None;
            self.wiki_suggest = None;
        }
        if self.slash.is_some() && self.slash_query().is_none() {
            self.slash = None;
        }
        self.sync_wiki_suggest();
        window.notify_text_input_changed(&self.focus);
        cx.emit(Changed::Text);
        cx.notify();
    }
    fn change_mode(&mut self, source: bool, read_only: bool) {
        let was_source = self.editor.source_mode();
        if was_source != source || read_only != self.read_only {
            self.edit_epoch = self.edit_epoch.wrapping_add(1);
        }
        if !was_source && source {
            self.prose.cancel_preedit();
            if !self.folds.is_empty() {
                self.folds.refresh(self.prose.doc(), self.prose.revision());
                self.saved_fold_keys = self.folds.snapshot_keys(self.prose.doc());
            }
            self.sync_prose_to_editor();
            self.editor.reproject();
        }
        if !source
            && was_source
            && (self.prose.load_error().is_some()
                || self.editor.document.revision() != self.synced_doc_revision)
        {
            self.sync_from_source();
        }
        let source = source || self.prose.load_error().is_some();
        self.editor.set_source_mode(source);
        if was_source != source {
            transfer_view_selection(&mut self.editor, &mut self.prose);
            if !source && !self.saved_fold_keys.is_empty() {
                let keys = std::mem::take(&mut self.saved_fold_keys);
                self.folds
                    .restore_keys(self.prose.doc(), self.prose.revision(), &keys);
            }
        }
        self.read_only = read_only;
        self.slash = None;
        self.wiki_suggest = None;
        self.image_resize = None;
        self.block_drag = None;
        self.hovered_block = None;
        self.selected_card = None;
        self.prose_overlay_dirty = true;
    }

    pub fn mode(
        &mut self,
        source: bool,
        read_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_mode(source, read_only);
        self.changed(window, cx);
        self.focus(window, cx);
    }
    /// Highlight tokens of a code block, mapped to visible offsets of `line`.
    /// Tokens are cached per block by content hash, so typing re-highlights
    /// only the block being edited.
    pub fn code_tokens(
        &self,
        index: usize,
        line: Range<usize>,
    ) -> Vec<(Range<usize>, u32, bool, bool)> {
        let projection = self.editor.projection();
        let Some(code) = projection.syntax.codes.get(index) else {
            return vec![];
        };
        let body = &self.editor.document.source()[code.body.clone()];
        let tokens = self
            .highlights
            .tokens(index, &code.language, body, self.palette.dark)
            .unwrap_or_default();
        if tokens.is_empty() {
            return vec![];
        }
        let (Ok(start), Ok(end)) = (
            projection.source_offset(line.start),
            projection.source_offset(line.end),
        ) else {
            return vec![];
        };
        tokens
            .iter()
            .filter_map(|t| {
                let absolute = code.body.start + t.range.start..code.body.start + t.range.end;
                let s = absolute.start.max(start);
                let e = absolute.end.min(end);
                if s >= e {
                    return None;
                }
                Some((
                    projection.visible_offset(s).ok()?..projection.visible_offset(e).ok()?,
                    t.rgb,
                    t.bold,
                    t.italic,
                ))
            })
            .collect()
    }

    pub fn set_english(&mut self, english: bool) {
        self.english = english;
        crate::desktop::editor_i18n::set_english(english);
    }

    pub fn set_input_blocked(&mut self, blocked: bool, cx: &mut Context<Self>) {
        if self.input_blocked != blocked {
            self.input_blocked = blocked;
            if blocked {
                self.image_resize = None;
                self.slash = None;
                self.table_picker = false;
                self.prose.cancel_preedit();
                let _ = self.editor.cancel_composition();
            }
            cx.notify();
        }
    }

    pub fn markdown_source(&self) -> &str {
        self.editor.document.source()
    }

    pub fn snapshot_markdown(&mut self) -> String {
        if self.uses_prose_canvas() {
            self.sync_prose_to_editor();
        }
        self.editor.document.source().to_owned()
    }

    pub fn view_mode(&self) -> crate::projection::ViewMode {
        if self.editor.source_mode() {
            crate::projection::ViewMode::Source
        } else if self.read_only {
            crate::projection::ViewMode::Reading
        } else {
            crate::projection::ViewMode::LivePreview
        }
    }

    pub fn set_view_mode(
        &mut self,
        mode: crate::projection::ViewMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mode(
            mode == crate::projection::ViewMode::Source,
            mode == crate::projection::ViewMode::Reading,
            window,
            cx,
        );
    }

    pub fn is_crlf(&self) -> bool {
        self.editor.document.source().contains("\r\n")
    }

    pub fn set_crlf(&mut self, crlf: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.snapshot_markdown();
        let target = if crlf {
            crate::document::apply_line_ending(&cur, crate::document::LineEnding::Crlf)
        } else {
            cur.replace("\r\n", "\n")
        };
        self.prose.set_crlf(crlf);
        if self.accept_saved_markdown(&target) {
            self.changed(window, cx);
        }
    }

    pub fn replace_document_markdown(
        &mut self,
        new_source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_buffer(new_source);
        self.changed(window, cx);
    }

    fn replace_buffer(&mut self, new_source: &str) {
        self.edit_epoch = self.edit_epoch.wrapping_add(1);
        self.prose.cancel_preedit();
        self.editor.cancel_composition();
        // A source edit may have happened since the last visual transaction.
        // Snapshot it before the full-document edit creates its undo boundary.
        if self.editor.source_mode() && self.editor.document.revision() != self.synced_doc_revision
        {
            self.sync_from_source();
        }
        let len = self.editor.document.source().len();
        if let Ok(true) = self.editor.document.replace(0..len, new_source) {
            self.editor.reproject();
            self.replace_prose_from_source();
        }
    }

    pub fn outline_headings(&self) -> Vec<(usize, u8, String)> {
        self.cached_headings().to_vec()
    }

    pub fn jump_to_outline_pos(&mut self, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_to_heading(pos, window, cx);
    }

    pub fn selected_plain_text(&self) -> String {
        if self.uses_prose_canvas() {
            self.prose.selected_text()
        } else {
            self.editor
                .selected_source_text()
                .unwrap_or_default()
                .to_owned()
        }
    }

    fn apply_image_paste(&mut self, alt: &str, url: &str) -> bool {
        // A confirmed upload may be applied before the closing modal's next
        // render. The clipboard command, not this callback, checks input_blocked.
        if self.read_only {
            return false;
        }
        let inserted = if self.is_prose_mode() {
            dropped_images::paste_visual(&mut self.prose, alt, url)
        } else {
            dropped_images::paste_source(&mut self.editor, alt, url)
        };
        if inserted {
            self.caret_placed = true;
            self.slash = None;
            self.selected_card = None;
            self.image_resize = None;
            self.prose_overlay_dirty = true;
        }
        inserted
    }

    pub fn insert_image_markdown(
        &mut self,
        alt: &str,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.apply_image_paste(alt, url) {
            return false;
        }
        if self.is_prose_mode() {
            self.after_prose_edit(window, cx);
        } else {
            self.changed(window, cx);
        }
        self.focus(window, cx);
        true
    }

    pub fn code_language_at(&self, node_pos: usize) -> Option<String> {
        if self.uses_prose_canvas() {
            self.prose.code_language_at(node_pos)
        } else {
            self.editor
                .projection()
                .syntax
                .codes
                .get(node_pos)
                .map(|c| c.language.clone())
        }
    }

    pub fn set_code_language(
        &mut self,
        node_pos: usize,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let clean = sanitize_code_language(language);
        let ok = if self.is_prose_mode() {
            if self.prose.set_code_language(node_pos, &clean) {
                self.after_prose_edit(window, cx);
                true
            } else {
                false
            }
        } else if self.editor.code_language(node_pos, &clean).is_ok() {
            self.changed(window, cx);
            true
        } else {
            false
        };
        self.focus(window, cx);
        ok
    }

    pub fn insert_frontmatter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only {
            self.block(18, window, cx);
        }
    }

    pub fn current_link_href(&self) -> Option<String> {
        if self.uses_prose_canvas() {
            self.prose.active_link_href()
        } else {
            None
        }
    }

    pub fn apply_link_href(&mut self, href: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only || self.prose.preedit().is_some() {
            return;
        }
        let trimmed = href.trim();
        if self.is_prose_mode() {
            let mut restore_to = None;
            if !trimmed.is_empty()
                && self.prose.selection().empty()
                && let Some((_, from, to)) = self.prose.active_link_span()
            {
                self.prose.set_text_selection(from, to);
                restore_to = Some(to);
            }
            let ok = if trimmed.is_empty() {
                self.prose.run_command("unsetLink", serde_json::Value::Null)
            } else {
                self.prose
                    .run_command("setLink", serde_json::json!({ "href": trimmed }))
            };
            if let Some(to) = restore_to {
                self.prose.set_text_selection(to, to);
            }
            if ok {
                self.after_prose_edit(window, cx);
            }
        } else if !trimmed.is_empty() {
            let Some(text) = self.editor.selected_source_text() else {
                return;
            };
            let label = if text.is_empty() { "link" } else { text };
            let md = format!("[{label}]({trimmed})");
            let _ = self.editor.insert(&md);
            self.changed(window, cx);
        }
        self.focus(window, cx);
    }

    pub fn scroll_offset_y(&self) -> f32 {
        f32::from(self.scroll.offset().y)
    }

    pub fn set_scroll_offset_y(&mut self, y: f32) {
        self.scroll.set_offset(point(px(0.), px(y)));
    }

    pub fn scroll_progress(&self) -> f32 {
        let max_y = f32::from(self.scroll.max_offset().y).abs();
        if max_y <= 1.0 {
            return 0.0;
        }
        (f32::from(-self.scroll.offset().y) / max_y).clamp(0.0, 1.0)
    }

    pub fn set_scroll_progress(&mut self, ratio: f32) {
        let max_y = f32::from(self.scroll.max_offset().y).abs();
        if max_y <= 1.0 {
            self.scroll.set_offset(point(px(0.), px(0.)));
        } else {
            let target = -(ratio.clamp(0.0, 1.0) * max_y);
            self.scroll.set_offset(point(px(0.), px(target)));
        }
    }

    pub fn clear_search_highlights(&mut self, cx: &mut Context<Self>) {
        if !self.search_highlights.is_empty() || self.active_search_match.is_some() {
            self.search_highlights = Default::default();
            self.active_search_match = None;
            cx.notify();
        }
    }

    pub fn find_visual_matches_in_scope(
        &self,
        opts: &crate::search::SearchOptions,
        scoped: bool,
        query: &str,
        scope: Option<Range<usize>>,
    ) -> Result<Vec<Range<usize>>, String> {
        self.prose
            .find_visual_matches_in_scope(opts, scoped, query, scope)
    }

    pub fn select_visual_match(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_visual_match_cx(range, cx);
        window.notify_text_input_changed(&self.focus);
    }

    pub fn select_source_match(
        &mut self,
        all_matches: Vec<Range<usize>>,
        active: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_source_match_cx(all_matches, active, cx);
    }

    pub fn replace_visual_ranges(
        &mut self,
        ranges: &[Range<usize>],
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let ok = self.prose.replace_visual_matches(ranges, replacement);
        if ok {
            self.after_prose_edit(window, cx);
        }
        ok
    }

    pub fn replace_source_range(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let len = self.editor.document.source().len();
        let lo = range.start.min(len);
        let hi = range.end.min(len);
        let _ = self.editor.document.replace(lo..hi, replacement);
        self.editor.reproject();
        self.sync_from_source();
        self.changed(window, cx);
    }

    pub fn replace_source_all_with_baseline(
        &mut self,
        baseline: &str,
        new_source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_source_all_with_baseline_cx(baseline, new_source, cx);
        window.notify_text_input_changed(&self.focus);
    }

    pub(in crate::desktop) fn changed_cx(&mut self, cx: &mut Context<Self>) {
        self.blink_on = true;
        self.block_select_all_armed = false;
        self.reveal = self.caret_placed;
        self.preferred_x = None;
        if self.editor.marked_range().is_some() || self.prose.preedit().is_some() {
            self.slash = None;
            self.wiki_suggest = None;
        }
        if self.slash.is_some() && self.slash_query().is_none() {
            self.slash = None;
        }
        self.sync_wiki_suggest();
        cx.emit(Changed::Text);
        cx.notify();
    }

    pub fn set_view_mode_cx(&mut self, mode: crate::projection::ViewMode, cx: &mut Context<Self>) {
        let source = mode == crate::projection::ViewMode::Source;
        let read_only = mode == crate::projection::ViewMode::Reading;
        self.change_mode(source, read_only);
        self.changed_cx(cx);
    }

    pub fn replace_document_markdown_cx(&mut self, new_source: &str, cx: &mut Context<Self>) {
        self.replace_buffer(new_source);
        self.changed_cx(cx);
    }

    pub fn restore_viewport_cx(
        &mut self,
        cursor: usize,
        scroll_y_bits: u32,
        cx: &mut Context<Self>,
    ) {
        self.caret_placed = true;
        self.reveal = false;
        restore_cursor(&mut self.editor, &mut self.prose, cursor);
        self.prose_overlay_dirty = true;
        let raw_y = f32::from_bits(scroll_y_bits);
        let sy = if raw_y.is_finite() {
            raw_y.min(0.0)
        } else {
            0.0
        };
        self.scroll.set_offset(point(px(0.0), px(sy)));
        cx.notify();
    }

    pub fn active_outline_pos(&self) -> usize {
        if self.uses_prose_canvas() {
            self.active_prose_pos()
        } else {
            self.editor.document.selection().head
        }
    }

    /// Only source mode displays a line and column. Do not compute full
    /// document character counts or materialize the active prose paragraph.
    pub(in crate::desktop) fn source_position(&self) -> Option<(usize, usize)> {
        (self.editor.source_mode() && !self.read_only).then(|| source_line_col(&self.editor))
    }

    pub fn status_metrics(&self) -> ((usize, usize), usize, usize, &'static str) {
        let (_, has_crlf) = self.document_stats_and_crlf();
        let eol = if has_crlf { "CRLF" } else { "LF" };
        let src = self.editor.document.source();
        let total_lines = self.editor.document.line_starts().len();
        let total_chars = src.chars().count();
        if self.uses_prose_canvas() {
            let pos = self.prose.selection().head();
            let col = self
                .prose
                .active_textblock_snapshot()
                .map(|(s, e, t)| {
                    let u16_off = pos.saturating_sub(s).min(e.saturating_sub(s));
                    let b = crate::mv_core::document::utf16_to_byte(&t, u16_off, false);
                    t[..b].chars().count() + 1
                })
                .unwrap_or(1);
            ((total_lines, col), total_chars, total_lines, eol)
        } else {
            (source_line_col(&self.editor), total_chars, total_lines, eol)
        }
    }

    pub fn insert_image_markdown_cx(&mut self, alt: &str, url: &str, cx: &mut Context<Self>) {
        if !self.apply_image_paste(alt, url) {
            return;
        }
        if self.is_prose_mode() {
            self.sync_prose_to_editor();
        }
        self.changed_cx(cx);
    }

    pub fn jump_to_source_offset_cx(&mut self, byte_offset: usize, cx: &mut Context<Self>) {
        self.select_source_highlight(Some(byte_offset..byte_offset), cx);
    }

    pub fn select_visual_match_cx(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.caret_placed = true;
        self.prose.set_text_selection(range.start, range.end);
        self.prose_overlay_dirty = true;
        self.reveal = true;
        self.preferred_x = None;
        self.blink_on = true;
        self.block_select_all_armed = false;
        cx.emit(Changed::Selection);
        cx.notify();
    }

    pub fn select_source_match_cx(
        &mut self,
        all_matches: Vec<Range<usize>>,
        active: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.search_highlights = all_matches.into();
        self.select_source_highlight(active, cx);
    }

    pub(in crate::desktop) fn select_source_highlight(
        &mut self,
        active: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.active_search_match = active.clone();
        if let Some(r) = active {
            self.caret_placed = true;
            let _ = self.editor.document.select(Selection {
                anchor: r.start,
                head: r.end,
            });
            self.reveal = true;
        }
        cx.emit(Changed::Selection);
        cx.notify();
    }

    pub fn replace_visual_ranges_cx(
        &mut self,
        ranges: &[Range<usize>],
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let ok = self.prose.replace_visual_matches(ranges, replacement);
        if ok {
            self.finish_visual_replace_cx(cx);
        }
        ok
    }

    pub fn finish_visual_replace_cx(&mut self, cx: &mut Context<Self>) {
        self.caret_placed = true;
        self.sync_prose_to_editor();
        self.prose_overlay_dirty = true;
        self.changed_cx(cx);
    }

    pub fn accept_saved_markdown(&mut self, saved: &str) -> bool {
        accept_saved_text(
            &mut self.editor,
            &mut self.prose,
            &mut self.synced_doc_revision,
            saved,
        )
    }

    pub fn replace_source_range_cx(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let len = self.editor.document.source().len();
        let lo = range.start.min(len);
        let hi = range.end.min(len);
        let _ = self.editor.document.replace(lo..hi, replacement);
        self.editor.reproject();
        self.sync_from_source();
        self.changed_cx(cx);
    }

    pub fn replace_source_all_with_baseline_cx(
        &mut self,
        baseline: &str,
        new_source: &str,
        cx: &mut Context<Self>,
    ) {
        if self.read_only || self.markdown_source() != baseline {
            return;
        }
        self.replace_buffer(new_source);
        self.changed_cx(cx);
    }
}

impl Focusable for Writer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
