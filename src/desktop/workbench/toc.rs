//! Document outline (TOC) layout math, collapsible heading tree, and positioning.

use super::*;

/// Clamp docked outline width against fixed bounds and available canvas space
/// so the editor always retains at least 480px.
pub(crate) fn clamp_toc_width(raw_width: f32, canvas_w: f32) -> f32 {
    let max_for_canvas = (canvas_w - 480.0).clamp(MIN_TOC_WIDTH, MAX_TOC_WIDTH);
    if raw_width.is_finite() {
        raw_width.clamp(MIN_TOC_WIDTH, max_for_canvas)
    } else {
        DEFAULT_TOC_WIDTH.min(max_for_canvas)
    }
}

/// Compute the active heading index in `headings` for byte/UTF-16 position `pos`.
pub(crate) fn resolve_active_toc_heading(
    headings: &[(usize, u8, String)],
    pos: usize,
) -> Option<usize> {
    headings
        .partition_point(|(h_pos, _, _)| *h_pos <= pos)
        .checked_sub(1)
}

impl Workbench {
    pub(super) fn toggle_toc(&mut self, wide_canvas: bool, cx: &mut Context<Self>) {
        if wide_canvas {
            self.toc_pinned = !self.toc_pinned;
            self.toc_hover = false;
            self.toc_resizing = None;
            self.toc_resize_hover = false;
        } else {
            self.toc_narrow_open = !self.toc_narrow_open;
        }
        cx.notify();
    }

    pub(super) fn set_toc_position(&mut self, pos: TocPosition, cx: &mut Context<Self>) {
        if self.prefs.toc_position != pos {
            self.prefs.toc_position = pos;
            self.toc_hover = false;
            self.toc_resizing = None;
            self.toc_resize_hover = false;
            self.persist_prefs();
            cx.notify();
        }
    }

    pub(super) fn finish_toc_resize(&mut self, cx: &mut Context<Self>) {
        if self.toc_resizing.take().is_some() {
            self.prefs.toc_width = self.prefs.toc_width.clamp(MIN_TOC_WIDTH, MAX_TOC_WIDTH);
            self.persist_prefs();
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_toc_nodes(
        &self,
        headings: &[(usize, u8, String)],
        range: std::ops::Range<usize>,
        min_level: u8,
        active_heading: Option<usize>,
        surface: Palette,
        close_overlay: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut nodes = Vec::new();
        let mut idx = range.start;
        while idx < range.end {
            let (pos, level, ref text) = headings[idx];
            let mut child_end = idx + 1;
            while child_end < range.end && headings[child_end].1 > level {
                child_end += 1;
            }
            let has_children = child_end > idx + 1;
            let is_open = !self.toc_collapsed.contains(&idx);
            let is_current = active_heading == Some(idx);
            let rel_depth = f32::from(level.saturating_sub(min_level));
            let indent = rel_depth * 14.0;
            let ui_sz = f32::from(self.prefs.ui_scale) + 0.5;
            let subtle_ink = mix_rgb(surface.ink, surface.muted, 0.58);
            let title = if text.is_empty() {
                "#".to_owned()
            } else {
                text.clone()
            };
            let toc_fg: gpui_kit::Hsla = rgb(if is_current {
                surface.accent
            } else if level == min_level {
                surface.ink
            } else {
                subtle_ink
            })
            .into();

            let row = div()
                .w_full()
                .h(px(31.0))
                .pl(px(indent))
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(if has_children {
                    Button::new(("toc-fold", idx))
                        .ghost()
                        .size(px(18.0))
                        .p(px(0.0))
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .text_color(rgb(surface.muted))
                        .child(
                            icon(if is_open { "chevron" } else { "chevron-right" })
                                .with_size(px(12.0)),
                        )
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            if !wb.toc_collapsed.remove(&idx) {
                                wb.toc_collapsed.insert(idx);
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                } else {
                    div().w(px(18.0)).flex_shrink_0().into_any_element()
                })
                .child(
                    Button::new(("toc-heading", pos))
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .h(px(29.0))
                        .px(px(8.0))
                        .rounded(px(7.0))
                        .text_color(toc_fg)
                        .when(is_current, |b| {
                            b.bg(Palette::hsla_alpha(
                                surface.accent,
                                if surface.dark { 0.14 } else { 0.08 },
                            ))
                        })
                        .cursor_pointer()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .when(is_current, |d| {
                                    d.child(
                                        div()
                                            .w(px(2.5))
                                            .h(px(14.0))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(surface.accent)),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(if level == min_level {
                                            ui_sz + 0.5
                                        } else {
                                            ui_sz
                                        }))
                                        .font_weight(if is_current || level == min_level {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(title),
                                ),
                        )
                        .on_click(cx.listener(move |wb, _, window, cx| {
                            if close_overlay {
                                wb.toc_narrow_open = false;
                                wb.toc_hover = false;
                            }
                            if let Some(t) = wb.tabs.get(wb.active_tab) {
                                t.writer.update(cx, |v, cx| {
                                    v.jump_to_outline_pos(pos, window, cx);
                                    v.focus(window, cx);
                                });
                            }
                            cx.notify();
                        })),
                );
            nodes.push(row.into_any_element());
            if has_children && is_open {
                let mut children = self.build_toc_nodes(
                    headings,
                    (idx + 1)..child_end,
                    min_level,
                    active_heading,
                    surface,
                    close_overlay,
                    cx,
                );
                nodes.append(&mut children);
            }
            idx = child_end;
        }
        nodes
    }

    pub(super) fn render_toc_tree(
        &self,
        headings: &[(usize, u8, String)],
        active_heading: Option<usize>,
        surface: Palette,
        close_overlay: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let min_level = headings.iter().map(|h| h.1).min().unwrap_or(1);
        let nodes = self.build_toc_nodes(
            headings,
            0..headings.len(),
            min_level,
            active_heading,
            surface,
            close_overlay,
            cx,
        );
        let list = div()
            .id(if close_overlay {
                "toc-peek-list"
            } else {
                "toc-inline-list"
            })
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.toc_scroll)
            .px(px(10.0))
            .py(px(4.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .children(nodes);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .vertical_scrollbar(&self.toc_scroll)
    }
}
