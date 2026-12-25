//! Custom GPUI `Element` that shapes, lays out, and paints a single ProseMirror textblock.

use super::layout::{
    DocToDispBias, PillKind, ProseLayout, ShapedSegment, TextBlockLayout, VirtualMarker,
    caret_position_for_index, disp_byte_to_doc_u16, doc_u16_to_disp_byte, u16_to_byte,
};
use crate::desktop::writer::Writer;
use crate::rich_editor::model::utf16_len;
use gpui_kit::{component::ActiveTheme, *};
use std::{cell::RefCell, ops::Range, rc::Rc};

/// Custom GPUI Element that shapes, lays out, and paints a single ProseMirror
/// textblock (paragraph, heading, code block, or cell paragraph) with exact
/// mark styling, syntect code tokens, selection highlights, IME underline, and caret.
pub(super) struct TextBlockElement {
    pub(super) writer: Entity<Writer>,
    pub(super) layout: Rc<RefCell<ProseLayout>>,
    pub(super) content_start: usize,
    pub(super) content_end: usize,
    pub(super) text: String,
    pub(super) virtual_markers: Vec<VirtualMarker>,
    pub(super) runs_spec: Vec<StyledSpan>,
    pub(super) placeholder: Option<SharedString>,
    pub(super) font_size: Pixels,
    pub(super) line_height: Pixels,
    pub(super) base_weight: FontWeight,
    pub(super) is_code: bool,
    pub(super) soft_wrap: bool,
    pub(super) gutter_width: Pixels,
    pub(super) dimmed: bool,
    pub(super) align: TextAlign,
    pub(super) text_color: Hsla,
}

#[derive(Clone)]
pub(super) struct StyledSpan {
    pub(super) len: usize,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) strike: bool,
    pub(super) underline: bool,
    pub(super) code: bool,
    pub(super) math: bool,
    pub(super) math_delim: bool,
    pub(super) syntax_delim: bool,
    pub(super) highlight: bool,
    pub(super) link: bool,
    pub(super) color_override: Option<u32>,
    pub(super) bg_override: Option<u32>,
}

/// At a soft wrap the start belongs to the next row, but the exclusive end
/// belongs to the previous row. Only paint rows containing part of the pill.
fn pill_endpoints(
    shape: &WrappedLine,
    bytes: &Range<usize>,
    line_height: Pixels,
) -> (Point<Pixels>, Point<Pixels>) {
    (
        caret_position_for_index(shape, bytes.start, line_height, true),
        caret_position_for_index(shape, bytes.end, line_height, false),
    )
}

/// Matches are sorted and disjoint. Clip them to a visible row and advance
/// through the UTF-8 text once, even when every character is a match.
fn row_search_hits<'a>(
    text: &'a str,
    row: Range<usize>,
    hits: &'a [Range<usize>],
) -> impl Iterator<Item = (&'a Range<usize>, Range<usize>)> + 'a {
    let first = hits.partition_point(|hit| hit.end <= row.start);
    let mut byte = 0;
    let mut pos = row.start;
    let mut advance = move |target: usize| {
        byte += u16_to_byte(&text[byte..], target.saturating_sub(pos));
        pos = target;
        byte
    };
    let end = row.end;
    hits[first..]
        .iter()
        .take_while(move |hit| hit.start < end)
        .map(move |hit| {
            let bytes = advance(hit.start.max(row.start))..advance(hit.end.min(end));
            (hit, bytes)
        })
}

impl TextBlockElement {
    fn paint_search_hits(&self, segs: &[ShapedSegment], writer: &Writer, window: &mut Window) {
        let hits = writer.search_highlights.as_slice();
        if hits.is_empty() {
            return;
        }
        let clip = window.content_mask().bounds;
        let first = segs.partition_point(|seg| seg.origin.y + seg.height <= clip.top());
        let p = writer.palette;
        let normal = p.highlight_bg_alpha(false);
        let active = p.accent_soft_alpha(if p.dark { 0.42 } else { 0.36 });
        for seg in segs[first..]
            .iter()
            .take_while(|seg| seg.origin.y < clip.bottom())
        {
            let start = self.content_start + seg.u16_range.start;
            let end = self.content_start + seg.u16_range.end;
            let first_hit = hits.partition_point(|hit| hit.end <= start);
            if start >= end || hits.get(first_hit).is_none_or(|hit| hit.start >= end) {
                continue;
            }
            let text = &self.text[seg.byte_range.clone()];
            let shape = &seg.shape;
            if !self.virtual_markers.is_empty() {
                for hit in hits[first_hit..].iter().take_while(|hit| hit.start < end) {
                    let s_doc = hit.start.max(start) - self.content_start;
                    let e_doc = hit.end.min(end) - self.content_start;
                    let a = caret_position_for_index(
                        shape,
                        doc_u16_to_disp_byte(
                            text,
                            seg.byte_range.start,
                            seg.u16_range.start,
                            &self.virtual_markers,
                            s_doc,
                            DocToDispBias::AfterOpen,
                        ),
                        self.line_height,
                        true,
                    );
                    let b = caret_position_for_index(
                        shape,
                        doc_u16_to_disp_byte(
                            text,
                            seg.byte_range.start,
                            seg.u16_range.start,
                            &self.virtual_markers,
                            e_doc,
                            DocToDispBias::BeforeAll,
                        ),
                        self.line_height,
                        false,
                    );
                    let color = if writer.active_search_match.as_ref() == Some(hit) {
                        active
                    } else {
                        normal
                    };
                    crate::desktop::ui::paint_wrapped_line_range_selection(
                        shape,
                        seg.origin,
                        a,
                        b,
                        self.font_size,
                        self.line_height,
                        color,
                        window,
                    );
                }
                continue;
            }
            let layout = &shape.unwrapped_layout;
            // Wrap boundaries are the first glyphs on subsequent visual rows.
            let boundary = |row: usize| {
                let wrap = shape.wrap_boundaries.get(row.checked_sub(1)?)?;
                layout.runs.get(wrap.run_ix)?.glyphs.get(wrap.glyph_ix)
            };
            let first_row = (f32::from(clip.top() - seg.origin.y) / f32::from(self.line_height))
                .floor()
                .max(0.) as usize;
            let mut byte = boundary(first_row).map_or(0, |g| text.floor_char_boundary(g.index));
            let mut pos = start + utf16_len(&text[..byte]);
            // GPUI's x_for_index scans from the first glyph on every call.
            // All endpoints here are ordered, so reuse one forward iterator.
            let mut glyphs = layout.runs.iter().flat_map(|run| &run.glyphs).peekable();
            let mut x_for_index = |index: usize| {
                while glyphs.peek().is_some_and(|g| g.index < index) {
                    glyphs.next();
                }
                glyphs.peek().map_or(layout.width, |g| g.position.x)
            };
            for row in first_row..=shape.wrap_boundaries.len() {
                let y = self.line_height * row as f32;
                if seg.origin.y + y >= clip.bottom() {
                    break;
                }
                let left = boundary(row).map_or(px(0.), |g| g.position.x);
                let next_byte = boundary(row + 1)
                    .map_or(text.len(), |g| text.floor_char_boundary(g.index))
                    .max(byte);
                let line = &text[byte..next_byte];
                let next_pos = if next_byte == text.len() {
                    end
                } else {
                    pos + utf16_len(line)
                };
                for (hit, bytes) in row_search_hits(line, pos..next_pos, &hits[first_hit..]) {
                    let a = x_for_index(byte + bytes.start) - left;
                    if seg.origin.x + a >= clip.right() {
                        break;
                    }
                    let b = x_for_index(byte + bytes.end) - left;
                    if seg.origin.x + b <= clip.left() {
                        continue;
                    }
                    let color = if writer.active_search_match.as_ref() == Some(hit) {
                        active
                    } else {
                        normal
                    };
                    crate::desktop::ui::paint_wrapped_line_range_selection(
                        shape,
                        seg.origin,
                        point(a, y),
                        point(b, y),
                        self.font_size,
                        self.line_height,
                        color,
                        window,
                    );
                }
                byte = next_byte;
                pos = next_pos;
            }
        }
    }
}

#[::core::prelude::v1::test]
fn inline_pills_stay_on_the_correct_side_of_a_soft_wrap() {
    use std::sync::Arc;

    // Ten-pixel glyphs leave 80px after "Press ", too little for the shortcut.
    let split = 68;
    let len = split + "Ctrl+Shift+M".len();
    let mut line = WrappedLine::default();
    let layout = Arc::<WrappedLineLayout>::get_mut(&mut line).unwrap();
    layout.wrap_width = Some(px(760.));
    layout.wrap_boundaries.push(WrapBoundary {
        run_ix: 0,
        glyph_ix: split,
    });
    layout.unwrapped_layout = Arc::new(LineLayout {
        len,
        width: px(len as f32 * 10.),
        runs: vec![ShapedRun {
            font_id: FontId(0),
            glyphs: ShapedGlyphs::from_vec(
                (0..len)
                    .map(|index| ShapedGlyph {
                        id: GlyphId(0),
                        position: point(px(index as f32 * 10.), px(0.)),
                        index,
                        is_emoji: false,
                    })
                    .collect(),
            ),
        }],
        ..Default::default()
    });

    let height = px(24.);
    assert_eq!(
        pill_endpoints(&line, &(split..len), height),
        (point(px(0.), height), point(px(120.), height))
    );
    assert_eq!(
        pill_endpoints(&line, &(0..split), height).1,
        point(px(680.), px(0.))
    );
}

#[::core::prelude::v1::test]
fn search_hits_clip_to_visible_rows_without_losing_active_match_identity() {
    let mut hits: Vec<_> = (0..10_000).map(|n| n..n + 1).collect();
    hits.extend([
        10_000..10_003,
        10_004..10_005,
        10_005..10_008,
        10_008..10_009,
    ]);
    let row = "🙂\u{2002}甲乙";
    let selected: Vec<_> = row_search_hits(row, 10_001..10_006, &hits)
        .map(|(hit, bytes)| (hit.clone(), &row[bytes]))
        .collect();
    assert_eq!(
        selected,
        [
            (10_000..10_003, "🙂"),
            (10_004..10_005, "甲"),
            (10_005..10_008, "乙")
        ]
    );
    assert!(
        row_search_hits("甲", 10_009..10_010, &hits)
            .next()
            .is_none()
    );
}

impl Element for TextBlockElement {
    type RequestLayoutState = Rc<RefCell<Vec<ShapedSegment>>>;
    type PrepaintState = Vec<ShapedSegment>;

    fn id(&self) -> Option<ElementId> {
        Some(("pm-tb", self.content_start).into())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let segs_out = Rc::new(RefCell::new(Vec::new()));
        let out_clone = segs_out.clone();
        let text = self.text.clone();
        let virtual_markers = self.virtual_markers.clone();
        let runs_spec = self.runs_spec.clone();
        let placeholder = self.placeholder.clone();
        let font_size = self.font_size;
        let line_height = self.line_height;
        let base_weight = self.base_weight;
        let is_code = self.is_code;
        let soft_wrap = self.soft_wrap;
        let gutter_width = self.gutter_width;
        let dimmed = self.dimmed;
        let text_color = self.text_color;
        let view = self.writer.read(cx);
        let p = view.palette;
        let prose_font = view.prose_font;
        let effective_prose_font =
            if view.serif && prose_font == crate::desktop::theme::ProseFontPreset::System {
                crate::desktop::theme::ProseFontPreset::Serif
            } else {
                prose_font
            };
        let prose_family = crate::desktop::theme::resolve_prose_font_preset(
            effective_prose_font,
            &view.prose_font_family,
            &view.code_font_family,
            cx,
        );
        let prose_fallbacks =
            crate::desktop::theme::prose_font_fallbacks_for(effective_prose_font, cx);
        let code_fallbacks = crate::desktop::theme::prose_font_fallbacks_for(
            crate::desktop::theme::ProseFontPreset::Mono,
            cx,
        );
        let mono_font = crate::desktop::theme::resolve_code_font(&view.code_font_family, cx);

        let mut style = Style::default();
        if is_code && !soft_wrap {
            // Leave width Auto and disable flex shrinking so Taffy honors the measured
            // `max_line_w` inside `.overflow_x_scroll()`, while filling at least 100% width.
            style.flex_shrink = 0.0;
            style.min_size.width = relative(1.).into();
        } else {
            style.size.width = relative(1.).into();
            style.min_size.width = px(0.).into();
        }

        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known
                .width
                .unwrap_or_else(|| match available.width {
                    AvailableSpace::Definite(w) => w,
                    AvailableSpace::MinContent => px(24.),
                    AvailableSpace::MaxContent => px(640.),
                })
                .max(px(24.));
            let content_width = (width - gutter_width).max(px(24.));
            let wrap_width = if is_code && !soft_wrap {
                None
            } else {
                Some(content_width)
            };

            let base_family = if is_code {
                mono_font.clone()
            } else {
                prose_family.clone()
            };
            let mut base_font = font(base_family);
            base_font.weight = base_weight;
            base_font.fallbacks = if is_code {
                code_fallbacks.clone()
            } else {
                prose_fallbacks.clone()
            };

            let mut segments = Vec::new();
            let mut top = px(0.);
            let mut max_line_w = width;
            let show_gutter_numbers = is_code && gutter_width > px(0.);

            if text.is_empty() {
                let shown = placeholder.clone().unwrap_or_else(|| " ".into());
                let mut ph_color: Hsla = rgb(p.muted).into();
                ph_color.a = if dimmed {
                    0.22
                } else if p.dark {
                    0.58
                } else {
                    0.62
                };
                let run = TextRun {
                    len: shown.len(),
                    font: base_font,
                    color: ph_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                if let Ok(lines) =
                    window
                        .text_system()
                        .shape_text(shown, font_size, &[run], wrap_width, None)
                    && let Some(shape) = lines.into_iter().next()
                {
                    let h = shape.size(line_height).height.max(line_height);
                    segments.push(ShapedSegment {
                        byte_range: 0..0,
                        u16_range: 0..0,
                        pills: Vec::new(),
                        shape: Rc::new(shape),
                        origin: point(gutter_width, top),
                        height: h,
                        line_number: show_gutter_numbers.then_some(1),
                    });
                    top += h;
                }
            } else {
                // Split by hard newlines (important for codeBlock lines & hardBreaks)
                let mut byte_cursor = 0usize;
                let mut u16_cursor = 0usize;
                let mut span_idx = 0usize;
                let mut span_consumed = 0usize;

                for (line_idx, line) in text.split('\n').enumerate() {
                    let line_bytes = line.len();
                    let line_u16 =
                        disp_byte_to_doc_u16(line, byte_cursor, &virtual_markers, line.len());
                    let mut line_runs = Vec::new();
                    let mut line_pills: Vec<(Range<usize>, PillKind)> = Vec::new();
                    let mut remaining = line_bytes;
                    let mut line_off = 0usize;

                    while remaining > 0 && span_idx < runs_spec.len() {
                        let sp = &runs_spec[span_idx];
                        let avail = sp.len.saturating_sub(span_consumed);
                        if avail == 0 {
                            span_idx += 1;
                            span_consumed = 0;
                            continue;
                        }
                        let take = remaining.min(avail);
                        let mut r_font = if sp.code {
                            let mut cf = font(mono_font.clone());
                            cf.fallbacks = code_fallbacks.clone();
                            cf
                        } else {
                            base_font.clone()
                        };
                        if sp.syntax_delim {
                            r_font.weight = FontWeight::NORMAL;
                            r_font.style = FontStyle::Normal;
                        } else {
                            if sp.bold {
                                r_font.weight = FontWeight::BOLD;
                            }
                            if sp.italic {
                                r_font.style = FontStyle::Italic;
                            }
                            if sp.math {
                                r_font = font(mono_font.clone());
                                r_font.fallbacks = code_fallbacks.clone();
                                r_font.style = FontStyle::Italic;
                            }
                        }
                        let mut color: Hsla = if sp.syntax_delim {
                            Hsla {
                                a: if dimmed {
                                    0.14
                                } else if p.dark {
                                    0.44
                                } else {
                                    0.42
                                },
                                ..rgb(p.muted).into()
                            }
                        } else if let Some(rgb_val) = sp.color_override {
                            rgb(p.adapt_inline_fg(rgb_val)).into()
                        } else if sp.math_delim {
                            Hsla {
                                a: if dimmed { 0.14 } else { 0.36 },
                                ..rgb(p.accent).into()
                            }
                        } else if sp.math || sp.link {
                            rgb(p.accent).into()
                        } else if sp.code {
                            rgb(p.heading_ink()).into()
                        } else if sp.bold {
                            Hsla {
                                a: text_color.a,
                                ..rgb(p.heading_ink()).into()
                            }
                        } else {
                            text_color
                        };
                        if dimmed && !sp.syntax_delim {
                            color.a *= 0.26;
                        }
                        // Record compact rounded pill ranges (painted at glyph height in `paint()`,
                        // avoiding ugly full-line-height rectangles from TextRun::background_color)
                        if let Some(bg_hex) = sp.bg_override {
                            if let Some((last_r, kind)) = line_pills.last_mut()
                                && *kind == PillKind::BgColor(bg_hex)
                                && last_r.end == line_off
                            {
                                last_r.end = line_off + take;
                            } else {
                                line_pills
                                    .push((line_off..line_off + take, PillKind::BgColor(bg_hex)));
                            }
                        } else if sp.math {
                            if let Some((last_r, kind)) = line_pills.last_mut()
                                && *kind == PillKind::Math
                                && last_r.end == line_off
                            {
                                last_r.end = line_off + take;
                            } else {
                                line_pills.push((line_off..line_off + take, PillKind::Math));
                            }
                        } else if sp.highlight {
                            if let Some((last_r, kind)) = line_pills.last_mut()
                                && *kind == PillKind::Highlight
                                && last_r.end == line_off
                            {
                                last_r.end = line_off + take;
                            } else {
                                line_pills.push((line_off..line_off + take, PillKind::Highlight));
                            }
                        } else if sp.code {
                            if let Some((last_r, kind)) = line_pills.last_mut()
                                && *kind == PillKind::Code
                                && last_r.end == line_off
                            {
                                last_r.end = line_off + take;
                            } else {
                                line_pills.push((line_off..line_off + take, PillKind::Code));
                            }
                        }
                        let underline = if sp.syntax_delim {
                            None
                        } else if sp.link {
                            Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(Hsla {
                                    a: if dimmed { 0.18 } else { 0.55 },
                                    ..rgb(p.accent).into()
                                }),
                                wavy: false,
                            })
                        } else if sp.underline {
                            Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(color),
                                wavy: false,
                            })
                        } else {
                            None
                        };
                        let strikethrough = if !sp.syntax_delim && sp.strike {
                            Some(StrikethroughStyle {
                                thickness: px(1.),
                                color: Some(color),
                            })
                        } else {
                            None
                        };
                        line_runs.push(TextRun {
                            len: take,
                            font: r_font,
                            color,
                            background_color: None,
                            underline,
                            strikethrough,
                        });
                        remaining -= take;
                        line_off += take;
                        span_consumed += take;
                        if span_consumed >= sp.len {
                            span_idx += 1;
                            span_consumed = 0;
                        }
                    }

                    // Advance past the '\n' byte in runs_spec if present
                    let shown: SharedString = if line.is_empty() {
                        let mut c = text_color;
                        if dimmed {
                            c.a *= 0.26;
                        }
                        line_runs.clear();
                        line_runs.push(TextRun {
                            len: 1,
                            font: base_font.clone(),
                            color: c,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        });
                        " ".into()
                    } else {
                        line.to_owned().into()
                    };

                    if let Ok(shaped_lines) = window
                        .text_system()
                        .shape_text(shown, font_size, &line_runs, wrap_width, None)
                    {
                        for (sub_idx, shape) in shaped_lines.into_iter().enumerate() {
                            let sz = shape.size(line_height);
                            let h = sz.height.max(line_height);
                            if is_code {
                                max_line_w = max_line_w.max(sz.width + px(16.));
                            }
                            segments.push(ShapedSegment {
                                byte_range: byte_cursor..byte_cursor + line_bytes,
                                u16_range: u16_cursor..u16_cursor + line_u16,
                                pills: std::mem::take(&mut line_pills),
                                shape: Rc::new(shape),
                                origin: point(gutter_width, top),
                                height: h,
                                line_number: (show_gutter_numbers && sub_idx == 0)
                                    .then_some(line_idx + 1),
                            });
                            top += h;
                        }
                    }

                    // Consume the '\n' in runs_spec
                    let mut nl_skip = 1usize;
                    while nl_skip > 0 && span_idx < runs_spec.len() {
                        let avail = runs_spec[span_idx].len.saturating_sub(span_consumed);
                        if avail == 0 {
                            span_idx += 1;
                            span_consumed = 0;
                        } else {
                            let take = nl_skip.min(avail);
                            nl_skip -= take;
                            span_consumed += take;
                            if span_consumed >= runs_spec[span_idx].len {
                                span_idx += 1;
                                span_consumed = 0;
                            }
                        }
                    }
                    byte_cursor += line_bytes + 1;
                    u16_cursor += line_u16 + 1;
                }
            }

            *out_clone.borrow_mut() = segments;
            size(
                if is_code && !soft_wrap {
                    max_line_w
                } else {
                    width
                },
                top.max(line_height),
            )
        });
        (id, segs_out)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) -> Vec<ShapedSegment> {
        let mut segs = state.borrow().clone();
        for seg in &mut segs {
            seg.origin += bounds.origin;
        }
        self.layout.borrow_mut().push(TextBlockLayout {
            content_start: self.content_start,
            content_end: self.content_end,
            text: self.text.clone(),
            virtual_markers: self.virtual_markers.clone(),
            lines: segs.clone(),
            bounds,
            font_size: self.font_size,
            line_height: self.line_height,
        });
        segs
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        segs: &mut Vec<ShapedSegment>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let writer = self.writer.read(cx);
        let p = writer.palette;
        let sel = writer.prose.selection();
        let is_cell_selection = sel
            .as_custom::<crate::rich_editor::tables::CellSelection>()
            .is_some();
        let (sel_from, sel_to) = (sel.from(), sel.to());
        let sel_head = sel.head();
        let focus = writer.focus_handle_clone();
        let is_focused = focus.is_focused(window);
        let caret_visible = sel.empty()
            && !is_cell_selection
            && writer.caret_placed
            && writer.selected_card_pos().is_none()
            && writer.blink_on
            && !writer.read_only
            && is_focused;
        let caret_downstream = writer.caret_downstream;
        let preedit = writer.prose.preedit().cloned();

        // 1. Paint subtle, feather-light inline code / highlight pills BEFORE selection & text
        let pill_h = (self.font_size * 1.24).min(self.line_height - px(2.));
        let pill_vpad = (self.line_height - pill_h) / 2.;
        for seg in segs.iter() {
            if seg.pills.is_empty() {
                continue;
            }
            for (byte_r, kind) in &seg.pills {
                let (a, b) = pill_endpoints(&seg.shape, byte_r, self.line_height);
                let bg = match kind {
                    PillKind::Code => p.code_bg(self.dimmed),
                    PillKind::Highlight => p.highlight_bg_alpha(self.dimmed),
                    PillKind::Math => p.accent_soft_alpha(if self.dimmed {
                        0.05
                    } else if p.dark {
                        0.16
                    } else {
                        0.09
                    }),
                    PillKind::BgColor(hex) => p.adapt_inline_bg(*hex, self.dimmed),
                };
                let mut y = a.y;
                while y <= b.y {
                    let x = if y == a.y { a.x } else { px(0.) };
                    let right = if y == b.y {
                        b.x
                    } else {
                        seg.shape.width().max(px(6.))
                    };
                    let rect = Bounds::new(
                        seg.origin + point(x - px(2.5), y + pill_vpad),
                        size((right - x + px(5.)).max(px(6.)), pill_h),
                    );
                    window.paint_quad(quad(
                        rect,
                        Corners::all(px(3.5)),
                        bg,
                        Edges::default(),
                        transparent_black(),
                        BorderStyle::Solid,
                    ));
                    y += self.line_height;
                }
            }
        }

        // 2. Paint matches beneath the selection, text, and IME decorations.
        self.paint_search_hits(segs, writer, window);
        if !is_cell_selection
            && sel_from < sel_to
            && sel_to > self.content_start
            && sel_from < self.content_end
        {
            let b_from = sel_from.max(self.content_start) - self.content_start;
            let b_to = sel_to.min(self.content_end) - self.content_start;
            for seg in segs.iter() {
                if b_to <= seg.u16_range.start || b_from >= seg.u16_range.end {
                    continue;
                }
                let seg_text = &self.text[seg.byte_range.clone()];
                let s_doc = b_from.max(seg.u16_range.start);
                let e_doc = b_to.min(seg.u16_range.end);
                let a = if seg_text.is_empty() {
                    point(px(0.), px(0.))
                } else {
                    caret_position_for_index(
                        &seg.shape,
                        doc_u16_to_disp_byte(
                            seg_text,
                            seg.byte_range.start,
                            seg.u16_range.start,
                            &self.virtual_markers,
                            s_doc,
                            DocToDispBias::AfterOpen,
                        ),
                        self.line_height,
                        true,
                    )
                };
                let b = if seg_text.is_empty() {
                    point(px(6.), px(0.))
                } else {
                    caret_position_for_index(
                        &seg.shape,
                        doc_u16_to_disp_byte(
                            seg_text,
                            seg.byte_range.start,
                            seg.u16_range.start,
                            &self.virtual_markers,
                            e_doc,
                            DocToDispBias::BeforeAll,
                        ),
                        self.line_height,
                        false,
                    )
                };
                crate::desktop::ui::paint_wrapped_line_range_selection(
                    &seg.shape,
                    seg.origin,
                    a,
                    b,
                    self.font_size,
                    self.line_height,
                    p.selection_bg_focused(is_focused),
                    window,
                );
            }
        }

        // 3. Paint text lines
        for seg in segs.iter() {
            let _ = seg
                .shape
                .paint(seg.origin, self.line_height, self.align, None, window, cx);
        }

        // Paint aligned logical line numbers in the left gutter for soft-wrapped code blocks.
        if self.is_code && self.gutter_width > px(0.) {
            let clip = window.content_mask().bounds;
            let gutter_font = font(cx.theme().mono_font_family.clone());
            let gutter_size = self.font_size * 0.88;
            let gutter_color = Hsla {
                a: if self.dimmed { 0.18 } else { 0.52 },
                ..rgb(p.muted).into()
            };
            let num_box_w = (self.gutter_width - px(10.)).max(px(12.));
            for seg in segs.iter() {
                if seg.origin.y + self.line_height < clip.top() || seg.origin.y > clip.bottom() {
                    continue;
                }
                let Some(no) = seg.line_number else {
                    continue;
                };
                let label: SharedString = no.to_string().into();
                let run = TextRun {
                    len: label.len(),
                    font: gutter_font.clone(),
                    color: gutter_color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                if let Ok(shaped) =
                    window
                        .text_system()
                        .shape_text(label, gutter_size, &[run], None, None)
                    && let Some(line_shape) = shaped.into_iter().next()
                {
                    let x = bounds.left() + (num_box_w - line_shape.width()).max(px(0.));
                    let _ = line_shape.paint(
                        point(x, seg.origin.y),
                        self.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
            }
        }

        // 3. Paint IME preedit underline if active inside this block
        if let Some(pre) = preedit
            && pre.to > self.content_start
            && pre.from < self.content_end
        {
            let b_from = pre.from.max(self.content_start) - self.content_start;
            let b_to = pre.to.min(self.content_end) - self.content_start;
            for seg in segs.iter() {
                if b_to <= seg.u16_range.start || b_from >= seg.u16_range.end {
                    continue;
                }
                let seg_text = &self.text[seg.byte_range.clone()];
                let s_doc = b_from.max(seg.u16_range.start);
                let e_doc = b_to.min(seg.u16_range.end);
                let a = seg
                    .shape
                    .position_for_index(
                        doc_u16_to_disp_byte(
                            seg_text,
                            seg.byte_range.start,
                            seg.u16_range.start,
                            &self.virtual_markers,
                            s_doc,
                            DocToDispBias::AfterOpen,
                        ),
                        self.line_height,
                    )
                    .unwrap_or_default();
                let b = seg
                    .shape
                    .position_for_index(
                        doc_u16_to_disp_byte(
                            seg_text,
                            seg.byte_range.start,
                            seg.u16_range.start,
                            &self.virtual_markers,
                            e_doc,
                            DocToDispBias::BeforeAll,
                        ),
                        self.line_height,
                    )
                    .unwrap_or_default();
                window.paint_quad(fill(
                    Bounds::new(
                        seg.origin + point(a.x, a.y + self.line_height - px(2.)),
                        size((b.x - a.x).max(px(4.)), px(1.5)),
                    ),
                    rgb(p.accent),
                ));
            }
        }

        // 4. Paint blinking caret if inside this textblock
        if caret_visible && sel_head >= self.content_start && sel_head <= self.content_end {
            let rel_u16 = sel_head - self.content_start;
            if let Some(seg) = segs
                .iter()
                .find(|s| rel_u16 >= s.u16_range.start && rel_u16 <= s.u16_range.end)
                .or_else(|| segs.last())
            {
                let seg_text = &self.text[seg.byte_range.clone()];
                let local_pt = if seg_text.is_empty() {
                    point(px(0.), px(0.))
                } else {
                    caret_position_for_index(
                        &seg.shape,
                        doc_u16_to_disp_byte(
                            seg_text,
                            seg.byte_range.start,
                            seg.u16_range.start,
                            &self.virtual_markers,
                            rel_u16,
                            DocToDispBias::AfterOpen,
                        ),
                        self.line_height,
                        caret_downstream,
                    )
                };
                let height = (self.font_size * 1.25).min(self.line_height);
                let top = seg.origin.y + local_pt.y + (self.line_height - height) / 2.;
                window.paint_quad(fill(
                    Bounds::new(point(seg.origin.x + local_pt.x, top), size(px(1.5), height)),
                    rgb(p.accent),
                ));
            }
        }
    }
}
