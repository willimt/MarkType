//! Core GPUI `Writer` entity bridging the visual ProseMirror canvas and virtualized Source Mode.

mod actions;
mod blocks_catalog;
mod commands;
mod ime;
mod navigation;
mod render;
mod source_surface;

#[cfg(test)]
mod tests;

pub use actions::*;
pub use blocks_catalog::*;

use crate::desktop::theme::Palette;
use crate::mv_core::document::Selection;
use crate::mv_core::editing::Editor;
use crate::mv_core::markdown::Block;
use gpui_kit::{prelude::*, *};
use std::{cell::RefCell, ops::Range, rc::Rc};

/// Persisted sentinel value in `Preferences::column` representing Full-Width ("通栏") mode.
pub(crate) const COLUMN_FULL_SENTINEL: f32 = 960.0;

/// Compute `(max_box_w, pad_left, pad_right)` for the writing canvas given the
/// configured column tier, canvas mode, and available scroll viewport width.
///
/// - `column >= 960` ("通栏") removes the fixed width cap so the column fills the
///   available canvas width on both 13" laptops and wide desktop monitors.
/// - Constrained tiers (`640` / `720` / `840`) keep symmetric optical margins on
///   wide canvases and gracefully trim right-side slack on tighter viewports so
///   `宽栏` stays distinct from `通栏` on 13" screens.
pub(crate) fn resolve_column_layout(
    column: f32,
    is_prose_canvas: bool,
    avail_w: f32,
) -> (Option<f32>, f32, f32) {
    let is_full = column >= COLUMN_FULL_SENTINEL - 0.5;
    if is_prose_canvas {
        const LEFT_PAD: f32 = 12.0;
        const GUTTER_W: f32 = 74.0;
        const MIN_RIGHT_PAD: f32 = 36.0;
        const SYMMETRIC_RIGHT_PAD: f32 = LEFT_PAD + GUTTER_W; // 86.0
        if is_full {
            (None, LEFT_PAD, MIN_RIGHT_PAD)
        } else {
            let right_pad = if avail_w > 1.0 && avail_w < column + SYMMETRIC_RIGHT_PAD * 2.0 {
                // Trim excess right padding before pinching the text column on compact screens.
                (avail_w - column - SYMMETRIC_RIGHT_PAD).clamp(MIN_RIGHT_PAD, SYMMETRIC_RIGHT_PAD)
            } else {
                SYMMETRIC_RIGHT_PAD
            };
            (
                Some(column + SYMMETRIC_RIGHT_PAD + right_pad),
                LEFT_PAD,
                right_pad,
            )
        }
    } else if is_full {
        (None, 36.0, 36.0)
    } else {
        (Some(column + 96.0), 48.0, 48.0)
    }
}

/// Effective inner prose text width (in DIP) available for images and height estimates.
pub(crate) fn effective_prose_column(column: f32, avail_w: f32) -> f32 {
    let (max_box_w, pad_left, pad_right) = resolve_column_layout(column, true, avail_w);
    const GUTTER_W: f32 = 74.0;
    let overhead = pad_left + GUTTER_W + pad_right;
    if avail_w > 1.0 {
        let box_w = max_box_w.map_or(avail_w, |cap| cap.min(avail_w));
        (box_w - overhead).max(180.0)
    } else if max_box_w.is_none() {
        COLUMN_FULL_SENTINEL
    } else {
        column.max(180.0)
    }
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

pub enum Changed {
    Text,
    Selection,
    Code(usize),
    Link,
    OpenTarget(String),
    ContextMenu(Point<Pixels>),
    PasteImage(crate::desktop::media::ImagePayload),
    PasteImageFiles(Vec<std::path::PathBuf>),
    PickImage,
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

#[derive(Default)]
struct SourceVirtualState {
    line_heights: Vec<f32>,
    cached_metrics: (f32, f32),
    total_lines: usize,
    last_virtual_scroll_y: f32,
}

impl SourceVirtualState {
    fn is_virtualized(&self) -> bool {
        self.total_lines > SOURCE_VIRTUALIZE_THRESHOLD
    }

    fn reconcile(&mut self, metrics: (f32, f32), total_lines: usize) {
        self.total_lines = total_lines;
        if self.cached_metrics != metrics || self.line_heights.is_empty() {
            self.cached_metrics = metrics;
            self.line_heights.clear();
            self.line_heights.resize(total_lines, 0.0);
        } else if self.line_heights.len() != total_lines {
            self.line_heights.resize(total_lines, 0.0);
        }
    }
}

type CachedHeadings = (u64, bool, Vec<(usize, u8, String)>);

pub struct Writer {
    pub editor: Editor,
    pub prose: crate::prose_engine::ProseEngine,
    synced_prose_revision: u64,
    synced_doc_revision: u64,
    pub palette: Palette,
    pub prose_size: f32,
    pub line_height_ratio: f32,
    pub code_size: f32,
    pub column: f32,
    pub table_auto_width: bool,
    pub read_only: bool,
    pub serif: bool,
    pub prose_font: crate::desktop::theme::ProseFontPreset,
    pub prose_font_family: String,
    pub code_font_family: String,
    pub auto_pairs: bool,
    pub tab_size: u8,
    pub paragraph_focus: bool,
    pub typewriter: bool,
    pub base_dir: Option<std::path::PathBuf>,
    pub image_cache: crate::desktop::media::RemoteImageCache,
    pub load_remote_images: bool,
    pub english: bool,
    pub input_blocked: bool,
    pub search_highlights: Vec<Range<usize>>,
    pub active_search_match: Option<Range<usize>>,
    focus: FocusHandle,
    pub(in crate::desktop) scroll: ScrollHandle,
    layout: Vec<Row>,
    pub(in crate::desktop) prose_layout: Rc<RefCell<crate::desktop::prose_view::ProseLayout>>,
    source_virtual: Rc<RefCell<SourceVirtualState>>,
    pub(in crate::desktop) hovered_block: Option<usize>,
    pub(in crate::desktop) selected_image: Option<usize>,
    pub(in crate::desktop) block_select_all_armed: bool,
    pub(in crate::desktop) image_dims:
        RefCell<std::collections::HashMap<std::path::PathBuf, Option<(u32, u32)>>>,
    cached_stats: RefCell<
        Option<(
            u64,
            crate::mv_core::document::DocumentStats,
            bool,
            std::time::Instant,
        )>,
    >,
    cached_headings: RefCell<Option<CachedHeadings>>,
    pub(in crate::desktop) block_drag: Option<crate::desktop::prose_view::BlockDrag>,
    pub(in crate::desktop) text_color_picker:
        Option<Entity<gpui_kit::component::color_picker::ColorPickerState>>,
    pub(in crate::desktop) bg_color_picker:
        Option<Entity<gpui_kit::component::color_picker::ColorPickerState>>,
    pub(in crate::desktop) bubble_color_open: bool,
    _color_picker_subs: Vec<Subscription>,
    pub(in crate::desktop) prose_overlay_dirty: bool,
    bounds: Bounds<Pixels>,
    pub(in crate::desktop) dragging: bool,
    pub(in crate::desktop) drag_anchor: Option<usize>,
    pub(in crate::desktop) suppress_bubble: bool,
    pub(in crate::desktop) reveal: bool,
    pub(in crate::desktop) jump_to_top: bool,
    pub(in crate::desktop) scroll_anim: Option<ScrollAnim>,
    pub(in crate::desktop) heading_flash: Option<(usize, std::time::Instant)>,
    preferred_x: Option<Pixels>,
    pub(in crate::desktop) slash: Option<usize>,
    pub(in crate::desktop) table_picker: bool,
    pub(in crate::desktop) slash_table_dims: (usize, usize),
    slash_scroll: ScrollHandle,
    slash_resume: bool,
    pub(in crate::desktop) blink_on: bool,
    last_focused: bool,
    pub(in crate::desktop) caret_placed: bool,
    pub(in crate::desktop) caret_downstream: bool,
    last_typing: Option<(std::time::Instant, u64, usize)>,
    pub(in crate::desktop) copied_code: Option<(usize, std::time::Instant)>,
    pub(in crate::desktop) highlights: crate::desktop::highlight::Highlights,
    _blink: Task<()>,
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

impl Writer {
    pub fn new(source: impl Into<String>, palette: Palette, cx: &mut Context<Self>) -> Self {
        let initial = source.into();
        let start_empty = initial.is_empty();
        let prose = crate::prose_engine::ProseEngine::from_markdown(&initial);
        let synced_prose_revision = prose.revision();
        let blink = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(530))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if !this.read_only && this.caret_placed && this.last_focused {
                            this.blink_on = !this.blink_on;
                            // Refresh paint directly without notifying `Writer`, so caret blink
                            // never rebuilds the ProseMirror element tree.
                            cx.refresh_windows();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut writer = Self {
            editor: Editor::new(initial),
            prose,
            synced_prose_revision,
            synced_doc_revision: 0,
            palette,
            prose_size: 16.,
            line_height_ratio: 1.68,
            code_size: 14.,
            column: 720.,
            table_auto_width: true,
            read_only: false,
            serif: false,
            prose_font: crate::desktop::theme::ProseFontPreset::System,
            prose_font_family: String::new(),
            code_font_family: String::new(),
            auto_pairs: true,
            tab_size: 2,
            paragraph_focus: false,
            typewriter: false,
            base_dir: None,
            image_cache: crate::desktop::media::RemoteImageCache::new(false),
            load_remote_images: false,
            english: false,
            input_blocked: false,
            search_highlights: Vec::new(),
            active_search_match: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            layout: vec![],
            prose_layout: Rc::new(RefCell::new(
                crate::desktop::prose_view::ProseLayout::default(),
            )),
            source_virtual: Rc::new(RefCell::new(SourceVirtualState::default())),
            hovered_block: None,
            selected_image: None,
            block_select_all_armed: false,
            image_dims: RefCell::new(std::collections::HashMap::new()),
            cached_stats: RefCell::new(None),
            cached_headings: RefCell::new(None),
            block_drag: None,
            text_color_picker: None,
            bg_color_picker: None,
            bubble_color_open: false,
            _color_picker_subs: Vec::new(),
            prose_overlay_dirty: false,
            bounds: Bounds::default(),
            dragging: false,
            drag_anchor: None,
            suppress_bubble: false,
            reveal: false,
            jump_to_top: false,
            scroll_anim: None,
            heading_flash: None,
            preferred_x: None,
            slash: None,
            table_picker: false,
            slash_table_dims: (3, 3),
            slash_scroll: ScrollHandle::new(),
            slash_resume: false,
            blink_on: true,
            last_focused: false,
            caret_placed: start_empty,
            caret_downstream: true,
            last_typing: None,
            copied_code: None,
            highlights: Default::default(),
            _blink: blink,
        };
        if writer.prose.load_error().is_some() {
            writer.editor.set_source_mode(true);
        }
        writer
    }
    pub fn is_prose_mode(&self) -> bool {
        !self.read_only && !self.editor.source_mode()
    }
    /// True for both Visual Writing AND Preview (Reader) modes, which share
    /// one unified `prose_view` rendering engine for zero-jump mode switching.
    pub fn uses_prose_canvas(&self) -> bool {
        !self.editor.source_mode()
    }

    /// Cached document word/char stats and CRLF flag keyed by document revision.
    /// For large documents (>= 32 KiB), continuous typing is debounced (250ms) so
    /// status-bar statistics never stall the UI thread on every keystroke.
    pub(in crate::desktop) fn document_stats_and_crlf(
        &self,
    ) -> (crate::mv_core::document::DocumentStats, bool) {
        const LARGE_DOC_BYTES: usize = 32 * 1024;
        const LARGE_DOC_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(250);

        let rev = self.editor.document.revision();
        let source = self.editor.document.source();
        if let Some((cached_rev, stats, has_crlf, computed_at)) = *self.cached_stats.borrow() {
            if cached_rev == rev {
                return (stats, has_crlf);
            }
            if source.len() >= LARGE_DOC_BYTES && computed_at.elapsed() < LARGE_DOC_DEBOUNCE {
                return (stats, has_crlf);
            }
        }
        let stats = crate::mv_core::document::count_document_stats(source);
        let has_crlf = source.contains("\r\n");
        *self.cached_stats.borrow_mut() = Some((rev, stats, has_crlf, std::time::Instant::now()));
        (stats, has_crlf)
    }

    /// Cached TOC headings keyed by `(document revision, uses_prose_canvas)`.
    pub(in crate::desktop) fn cached_headings(&self) -> Vec<(usize, u8, String)> {
        let rev = self.editor.document.revision();
        let is_prose = self.uses_prose_canvas();
        if let Some((cached_rev, cached_prose, ref headings)) = *self.cached_headings.borrow()
            && cached_rev == rev
            && cached_prose == is_prose
        {
            return headings.clone();
        }
        let headings: Vec<(usize, u8, String)> = if is_prose {
            self.prose.headings()
        } else {
            let source = self.editor.document.source();
            self.editor
                .projection()
                .lines()
                .iter()
                .filter(|l| l.heading > 0)
                .filter_map(|l| {
                    source
                        .get(l.content.clone())
                        .map(|text| (l.content.start, l.heading, text.to_owned()))
                })
                .collect()
        };
        *self.cached_headings.borrow_mut() = Some((rev, is_prose, headings.clone()));
        headings
    }
    pub(in crate::desktop) fn focus_handle_clone(&self) -> FocusHandle {
        self.focus.clone()
    }
    pub fn sync_from_source(&mut self) {
        self.prose.set_markdown(self.editor.document.source());
        self.synced_prose_revision = self.prose.revision();
        self.synced_doc_revision = self.editor.document.revision();
        if self.prose.load_error().is_some() {
            self.editor.set_source_mode(true);
        }
        self.prose_overlay_dirty = true;
    }
    pub fn replace_prose_from_source(&mut self) {
        self.prose.replace_markdown(self.editor.document.source());
        self.synced_prose_revision = self.prose.revision();
        self.synced_doc_revision = self.editor.document.revision();
        if self.prose.load_error().is_some() {
            self.editor.set_source_mode(true);
        }
        self.prose_overlay_dirty = true;
    }
    pub fn sync_line_endings_from_source(&mut self) {
        self.prose
            .sync_line_endings_from_source(self.editor.document.source());
        self.synced_doc_revision = self.editor.document.revision();
    }
    fn sync_prose_to_editor(&mut self) {
        if self.prose.load_error().is_some()
            || self.prose.preedit().is_some()
            || self.prose.revision() == self.synced_prose_revision
        {
            return;
        }
        self.synced_prose_revision = self.prose.revision();
        let md = self.prose.to_markdown();
        if md != self.editor.document.source() {
            let (start, old_end, new_end) =
                crate::mv_core::document::changed_span(self.editor.document.source(), &md);
            self.editor.cancel_composition();
            let _ = self
                .editor
                .document
                .replace(start..old_end, &md[start..new_end]);
            self.editor.reproject();
        }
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
            let s = hex.trim().strip_prefix('#')?;
            let val = match s.len() {
                3 => {
                    let r = u8::from_str_radix(&s[0..1], 16).ok()? * 0x11;
                    let g = u8::from_str_radix(&s[1..2], 16).ok()? * 0x11;
                    let b = u8::from_str_radix(&s[2..3], 16).ok()? * 0x11;
                    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
                }
                6 => u32::from_str_radix(s, 16).ok()?,
                8 => u32::from_str_radix(&s[..6], 16).ok()?,
                _ => return None,
            };
            Some(rgb(val).into())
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
                if let Some(target_block) = self.prose.top_block_index_at(pos)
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
        }
        if self.slash.is_some() && self.slash_query().is_none() {
            self.slash = None;
        }
        window.notify_text_input_changed(&self.focus);
        cx.emit(Changed::Text);
        cx.notify();
    }
    pub fn mode(
        &mut self,
        source: bool,
        read_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_source = self.editor.source_mode();
        if !was_source && source {
            self.prose.cancel_preedit();
            self.sync_prose_to_editor();
            self.editor.reproject();
        }
        if !source && was_source && self.editor.document.revision() != self.synced_doc_revision {
            self.sync_from_source();
        }
        let source = source || self.prose.load_error().is_some();
        self.editor.set_source_mode(source);
        self.read_only = read_only;
        self.slash = None;
        self.block_drag = None;
        self.hovered_block = None;
        self.selected_image = None;
        self.prose_overlay_dirty = true;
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
        self.prose.set_crlf(crlf);
        let cur = self.snapshot_markdown();
        let target = if crlf {
            crate::document::apply_line_ending(&cur, crate::document::LineEnding::Crlf)
        } else {
            cur.replace("\r\n", "\n")
        };
        if target != self.editor.document.source() {
            let len = self.editor.document.source().len();
            let _ = self.editor.document.replace(0..len, &target);
            self.editor.reproject();
            self.synced_doc_revision = self.editor.document.revision();
            self.changed(window, cx);
        }
    }

    pub fn replace_document_markdown(
        &mut self,
        new_source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prose.cancel_preedit();
        self.editor.cancel_composition();
        let len = self.editor.document.source().len();
        let _ = self.editor.document.replace(0..len, new_source);
        self.editor.reproject();
        self.replace_prose_from_source();
        self.changed(window, cx);
    }

    pub fn outline_headings(&self) -> Vec<(usize, u8, String)> {
        self.cached_headings()
    }

    pub fn jump_to_outline_pos(&mut self, pos: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_to_heading(pos, window, cx);
    }

    pub fn selected_plain_text(&self) -> String {
        if self.uses_prose_canvas() {
            self.prose.selected_text()
        } else {
            let sel = self.editor.selection().range();
            self.editor.document.source()[sel].to_owned()
        }
    }

    pub fn insert_image_markdown(
        &mut self,
        alt: &str,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        if self.is_prose_mode() {
            if self.prose.insert_image(url, alt) {
                self.after_prose_edit(window, cx);
            }
        } else {
            self.caret_placed = true;
            let md = format!("![{alt}]({url})");
            let _ = self.editor.insert(&md);
            self.changed(window, cx);
        }
        self.focus(window, cx);
    }

    pub fn current_link_href(&self) -> Option<String> {
        if self.uses_prose_canvas() {
            self.prose.active_link_href()
        } else {
            None
        }
    }

    pub fn apply_link_href(&mut self, href: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let trimmed = href.trim();
        if self.is_prose_mode() {
            let ok = if trimmed.is_empty() {
                self.prose.run_command("unsetLink", serde_json::Value::Null)
            } else {
                self.prose
                    .run_command("setLink", serde_json::json!({ "href": trimmed }))
            };
            if ok {
                self.after_prose_edit(window, cx);
            }
        } else if !trimmed.is_empty() {
            let sel = self.editor.selection().range();
            let text = self.editor.document.source()[sel].to_owned();
            let label = if text.is_empty() { "link" } else { &text };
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

    pub fn clear_search_highlights(&mut self, cx: &mut Context<Self>) {
        if !self.search_highlights.is_empty() || self.active_search_match.is_some() {
            self.search_highlights.clear();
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
        self.caret_placed = true;
        self.prose.set_text_selection(range.start, range.end);
        self.prose_overlay_dirty = true;
        self.changed(window, cx);
        self.reveal = true;
    }

    pub fn select_source_match(
        &mut self,
        all_matches: Vec<Range<usize>>,
        active: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_highlights = all_matches;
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
        let _ = window;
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
        }
        if self.slash.is_some() && self.slash_query().is_none() {
            self.slash = None;
        }
        cx.emit(Changed::Text);
        cx.notify();
    }

    pub fn set_view_mode_cx(&mut self, mode: crate::projection::ViewMode, cx: &mut Context<Self>) {
        let source = mode == crate::projection::ViewMode::Source;
        let read_only = mode == crate::projection::ViewMode::Reading;
        let was_source = self.editor.source_mode();
        if !was_source && source {
            self.prose.cancel_preedit();
            self.sync_prose_to_editor();
            self.editor.reproject();
        }
        if !source && was_source && self.editor.document.revision() != self.synced_doc_revision {
            self.sync_from_source();
        }
        let source = source || self.prose.load_error().is_some();
        self.editor.set_source_mode(source);
        self.read_only = read_only;
        self.slash = None;
        self.block_drag = None;
        self.hovered_block = None;
        self.selected_image = None;
        self.prose_overlay_dirty = true;
        self.changed_cx(cx);
    }

    pub fn replace_document_markdown_cx(&mut self, new_source: &str, cx: &mut Context<Self>) {
        self.prose.cancel_preedit();
        self.editor.cancel_composition();
        let len = self.editor.document.source().len();
        let _ = self.editor.document.replace(0..len, new_source);
        self.editor.reproject();
        self.replace_prose_from_source();
        self.changed_cx(cx);
    }

    pub fn restore_viewport_cx(
        &mut self,
        cursor_byte: usize,
        scroll_y_bits: u32,
        cx: &mut Context<Self>,
    ) {
        let src = self.editor.document.source().to_owned();
        let byte = crate::document::clamp_to_char_boundary(&src, cursor_byte.min(src.len()));
        if self.uses_prose_canvas() {
            let max_pm = self.prose.doc().content().size();
            let pm = byte.min(max_pm);
            let _ = self.prose.set_text_selection(pm, pm);
            self.prose_overlay_dirty = true;
        } else {
            let _ = self.editor.document.select(Selection::caret(byte));
        }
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
            self.editor.selection().head
        }
    }

    pub fn status_metrics(&self) -> ((usize, usize), usize, usize, &'static str) {
        let (_, has_crlf) = self.document_stats_and_crlf();
        let eol = if has_crlf { "CRLF" } else { "LF" };
        let src = self.editor.document.source();
        let total_lines = src.bytes().filter(|&b| b == b'\n').count() + 1;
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
            let head = self.editor.selection().head;
            let clamped = crate::document::clamp_to_char_boundary(src, head.min(src.len()));
            let prefix = &src[..clamped];
            let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
            let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
            let col = prefix[line_start..].chars().count() + 1;
            ((line, col), total_chars, total_lines, eol)
        }
    }

    pub fn insert_image_markdown_cx(&mut self, alt: &str, url: &str, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.is_prose_mode() {
            if self.prose.insert_image(url, alt) {
                self.caret_placed = true;
                self.sync_prose_to_editor();
                self.prose_overlay_dirty = true;
                self.changed_cx(cx);
            }
        } else {
            self.caret_placed = true;
            let md = format!("![{alt}]({url})");
            let _ = self.editor.insert(&md);
            self.changed_cx(cx);
        }
    }

    pub fn jump_to_source_offset_cx(&mut self, byte_offset: usize, cx: &mut Context<Self>) {
        self.select_source_match_cx(
            self.search_highlights.clone(),
            Some(byte_offset..byte_offset),
            cx,
        );
    }

    pub fn select_visual_match_cx(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.caret_placed = true;
        self.prose.set_text_selection(range.start, range.end);
        self.prose_overlay_dirty = true;
        self.changed_cx(cx);
        self.reveal = true;
    }

    pub fn select_source_match_cx(
        &mut self,
        all_matches: Vec<Range<usize>>,
        active: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.search_highlights = all_matches;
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

    pub fn set_crlf_silent(&mut self, crlf: bool) {
        self.prose.set_crlf(crlf);
        let cur = self.snapshot_markdown();
        let target = if crlf {
            crate::document::apply_line_ending(&cur, crate::document::LineEnding::Crlf)
        } else {
            cur.replace("\r\n", "\n")
        };
        if target != self.editor.document.source() {
            let len = self.editor.document.source().len();
            let _ = self.editor.document.replace(0..len, &target);
            self.editor.reproject();
            self.synced_doc_revision = self.editor.document.revision();
        }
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
        _baseline: &str,
        new_source: &str,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let len = self.editor.document.source().len();
        let _ = self.editor.document.replace(0..len, new_source);
        self.editor.reproject();
        self.replace_prose_from_source();
        self.changed_cx(cx);
    }
}

impl Focusable for Writer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
