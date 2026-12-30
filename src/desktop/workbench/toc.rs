//! Document outline (TOC) layout math, collapsible heading tree, and positioning.

use super::*;
use gpui_kit::{ListSizingBehavior, UniformListScrollHandle, uniform_list};

mod reorder;
use reorder::SectionDrag;

const VIRTUAL_TOC_THRESHOLD: usize = 64;
const ROW_HEIGHT: f32 = 31.0;
const ROW_GAP: f32 = 3.0;

pub(super) fn canvas_width(available: f32, reference: f32) -> f32 {
    if reference > 0. {
        (available - reference - PANEL_DIVIDER_WIDTH).max(0.)
    } else {
        available
    }
}

/// Keep the original heading indices for folding, active highlighting and jumps.
/// An expanded outline needs no index map or copies of the heading strings.
struct TocRows {
    headings: Rc<[(usize, u8, String)]>,
    visible: Option<Vec<usize>>,
    min_level: u8,
}

impl TocRows {
    fn new(headings: Rc<[(usize, u8, String)]>, collapsed: &HashSet<usize>) -> Self {
        let mut min_level = headings.first().map_or(1, |h| h.1);
        for heading in headings.iter() {
            if min_level == 1 {
                break;
            }
            min_level = min_level.min(heading.1);
        }
        let visible = (!collapsed.is_empty()).then(|| {
            let mut indices = Vec::new();
            let mut folded_level = None;
            for (index, &(_, level, _)) in headings.iter().enumerate() {
                if folded_level.is_some_and(|parent| level > parent) {
                    continue;
                }
                indices.push(index);
                folded_level = collapsed.contains(&index).then_some(level);
            }
            indices
        });
        Self {
            headings,
            visible,
            min_level,
        }
    }

    fn len(&self) -> usize {
        self.visible.as_ref().map_or(self.headings.len(), Vec::len)
    }

    fn heading_index(&self, row: usize) -> usize {
        self.visible.as_ref().map_or(row, |indices| indices[row])
    }

    fn has_children(&self, index: usize) -> bool {
        self.headings
            .get(index + 1)
            .is_some_and(|next| next.1 > self.headings[index].1)
    }
}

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
    pub(super) fn has_dock_space(&self, window: &Window) -> bool {
        let width = f32::from(window.viewport_size().width);
        let available = if self.sidebar_visible(width) {
            width - clamp_sidebar_width(self.prefs.sidebar_width, width) - PANEL_DIVIDER_WIDTH
        } else {
            width
        };
        !self.zen_mode
            && canvas_width(available, self.reference_width(available)) >= DOCKED_TOC_MIN_WIDTH
    }

    pub(super) fn toggle_toc(&mut self, wide_canvas: bool, cx: &mut Context<Self>) {
        self.toc_hover = false;
        if wide_canvas {
            self.toc_pinned = !self.toc_pinned;
            self.toc_resizing = None;
            self.toc_resize_hover = false;
            self.prefs.toc_pinned = Some(self.toc_pinned);
            self.persist_prefs();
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

    fn build_toc_nodes(
        &self,
        rows: &TocRows,
        range: std::ops::Range<usize>,
        active_heading: Option<usize>,
        surface: Palette,
        close_overlay: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut nodes = Vec::with_capacity(range.len());
        let min_level = rows.min_level;
        let ui_sz = f32::from(self.prefs.ui_scale) + 0.5;
        let subtle_ink = mix_rgb(surface.ink, surface.muted, 0.58);
        let version = self
            .tabs
            .get(self.active_tab)
            .filter(|tab| !tab.writer.read(cx).read_only)
            .map(|tab| tab.search_version(cx));
        for row_index in range {
            let idx = rows.heading_index(row_index);
            let (pos, level, ref text) = rows.headings[idx];
            let has_children = rows.has_children(idx);
            let is_open = !self.toc_collapsed.contains(&idx);
            let is_current = active_heading == Some(idx);
            let rel_depth = f32::from(level.saturating_sub(min_level));
            let indent = rel_depth * 14.0;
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
                .h(px(ROW_HEIGHT))
                .when(rows.len() > VIRTUAL_TOC_THRESHOLD, |row| {
                    row.h(px(ROW_HEIGHT + ROW_GAP)).pb(px(ROW_GAP))
                })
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
                    div()
                        .id(("toc-heading", pos))
                        .flex()
                        .items_center()
                        .flex_1()
                        .min_w_0()
                        .h(px(29.0))
                        .px(px(8.0))
                        .rounded(px(7.0))
                        .text_color(toc_fg)
                        .hover(move |d| d.bg(rgb(surface.hover)))
                        .when_some(version, |d, version| {
                            let drag = SectionDrag::new(version, idx, &rows.headings, surface);
                            d.on_drag(drag, |item, _, _, cx| cx.new(|_| item.clone()))
                                .can_drop(move |payload, _, _| {
                                    payload
                                        .downcast_ref::<SectionDrag>()
                                        .is_some_and(|item| item.accepts(version, idx))
                                })
                                .drag_over::<SectionDrag>(move |d, item, _, _| {
                                    if !item.accepts(version, idx) {
                                        return d;
                                    }
                                    let d = d
                                        .bg(rgb(surface.accent_soft))
                                        .border_color(rgb(surface.accent));
                                    if item.index < idx {
                                        d.border_b_2()
                                    } else {
                                        d.border_t_2()
                                    }
                                })
                                .on_drop(cx.listener(move |wb, item: &SectionDrag, window, cx| {
                                    cx.stop_propagation();
                                    wb.reorder_section(item, idx, window, cx);
                                }))
                        })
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
                            wb.remember_location(cx);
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
        }
        nodes
    }

    pub(super) fn render_toc_tree(
        &self,
        headings: &Rc<[(usize, u8, String)]>,
        active_heading: Option<usize>,
        surface: Palette,
        close_overlay: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if headings.is_empty() {
            return div()
                .px(px(14.))
                .py(px(18.))
                .text_size(px(13.))
                .text_color(rgb(surface.muted))
                .child(self.tool_text(
                    "输入 # 和空格，写下第一个标题。",
                    "Type # and a space to start your first heading.",
                ));
        }
        let rows = TocRows::new(Rc::clone(headings), &self.toc_collapsed);
        let id = if close_overlay {
            "toc-peek-list"
        } else {
            "toc-inline-list"
        };
        let list = if rows.len() > VIRTUAL_TOC_THRESHOLD {
            // Keep the same offset when folding switches between the two list layouts.
            let scroll = UniformListScrollHandle::new();
            scroll.0.borrow_mut().base_handle = self.toc_scroll.clone();
            uniform_list(
                id,
                rows.len(),
                cx.processor(move |wb, range, _, cx| {
                    wb.build_toc_nodes(&rows, range, active_heading, surface, close_overlay, cx)
                }),
            )
            .with_sizing_behavior(ListSizingBehavior::Infer)
            .size_full()
            .track_scroll(&scroll)
            .px(px(10.0))
            .pt(px(4.0))
            .pb(px(4.0 - ROW_GAP))
            .into_any_element()
        } else {
            div()
                .id(id)
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.toc_scroll)
                .px(px(10.0))
                .py(px(4.0))
                .flex()
                .flex_col()
                .gap(px(ROW_GAP))
                .children(self.build_toc_nodes(
                    &rows,
                    0..rows.len(),
                    active_heading,
                    surface,
                    close_overlay,
                    cx,
                ))
                .into_any_element()
        };
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .vertical_scrollbar(&self.toc_scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_workspace_fits_the_panel_and_split_editor_reserves_its_divider() {
        let available = 1220. - DEFAULT_SIDEBAR_WIDTH - PANEL_DIVIDER_WIDTH;
        assert!(canvas_width(available, 0.) >= DOCKED_TOC_MIN_WIDTH);
        assert!(canvas_width(760., 0.) < DOCKED_TOC_MIN_WIDTH);
        assert!(canvas_width(available, 360.) < DOCKED_TOC_MIN_WIDTH);
        assert_eq!(
            canvas_width(DOCKED_TOC_MIN_WIDTH + 320., 320.),
            DOCKED_TOC_MIN_WIDTH - PANEL_DIVIDER_WIDTH
        );
    }

    #[test]
    fn folded_outline_preserves_nested_folds_and_original_heading_indices() {
        let headings: Rc<[_]> = [2, 4, 5, 4, 3, 2, 5, 2]
            .into_iter()
            .enumerate()
            .map(|(i, level)| (10 * i, level, format!("Heading {i}")))
            .collect();
        let visible = |rows: &TocRows| {
            (0..rows.len())
                .map(|row| rows.heading_index(row))
                .collect::<Vec<_>>()
        };
        let mut collapsed = HashSet::from([0, 1, 5]);
        let rows = TocRows::new(headings.clone(), &collapsed);
        assert_eq!(rows.min_level, 2);
        assert_eq!(visible(&rows), [0, 5, 7]);
        assert!(rows.has_children(0));
        assert!(rows.has_children(5));
        assert!(!rows.has_children(7));
        collapsed.remove(&0);
        let rows = TocRows::new(headings, &collapsed);
        assert_eq!(visible(&rows), [0, 1, 3, 4, 5, 7]);
        assert_eq!(rows.headings[rows.heading_index(4)].0, 50);
    }

    #[test]
    fn long_outline_shares_titles_and_maps_a_scrolled_range_after_folding() {
        let headings: Rc<[_]> = (0..500)
            .map(|i| (i * 10, if i % 5 == 0 { 1 } else { 2 }, format!("#{i}")))
            .collect();
        let all = TocRows::new(headings.clone(), &HashSet::new());
        assert!(Rc::ptr_eq(&all.headings, &headings));
        assert!(all.visible.is_none());
        assert_eq!(all.heading_index(499), 499);
        let folded = TocRows::new(headings, &HashSet::from([0, 450]));
        assert_eq!(folded.len(), 492);
        assert_eq!(folded.heading_index(446), 450);
        assert_eq!(folded.heading_index(447), 455);
        assert_eq!(folded.heading_index(491), 499);
    }
}
