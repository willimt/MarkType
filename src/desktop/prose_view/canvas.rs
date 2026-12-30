//! Top-level virtualized ProseMirror document canvas renderer and block-row chrome.

use super::blocks::{BlockCtx, render_block_node};
use super::hooks::{BlockBoundsProbe, ProseRootHook, ProseTailHook};
use super::layout::{BlockDrag, VIRTUALIZE_THRESHOLD, virtual_block_window, virtual_viewport};
use crate::desktop::assets::icon;
use crate::desktop::theme::Palette;
use crate::desktop::writer::{Writer, reflow_window_top};
use crate::rich_editor::model::Node;
use gpui_kit::{
    component::{
        Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::*,
    *,
};
use serde_json::Value;
use std::borrow::Cow;

/// Most headings and paragraphs have a single text child. Avoid flattening
/// their content into a new String just to estimate the initial height.
pub(super) fn estimate_text(node: &Node) -> Cow<'_, str> {
    if node.child_count() == 1
        && let Some(text) = node.child(0).text()
    {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(node.text_content())
    }
}

/// Render the entire ProseMirror document tree into native GPUI elements.
pub(in crate::desktop) fn render_prose_canvas(
    writer: &Writer,
    window_height: Pixels,
    cx: &mut Context<Writer>,
) -> AnyElement {
    let p = writer.palette;
    let doc = writer.prose.doc().clone();
    let active_top = writer.prose.active_top_block_index();
    let active_table_pos = writer.prose.active_table_pos();
    let is_empty = writer.prose.is_empty();
    let hovered_block = writer.hovered_block;
    let block_drag = writer.block_drag.clone();
    let sel = writer.prose.selection();
    let sel_empty = sel.empty();
    let sel_head = sel.head();
    let total_blocks = doc.child_count();
    let total_units = if block_drag.as_ref().is_some_and(|drag| drag.dragging) {
        writer
            .prose_layout
            .borrow_mut()
            .block_start(&writer.prose, total_blocks)
            .1
    } else {
        0
    };
    let prose_size = writer.prose_size;
    let lh_ratio = writer.line_height_ratio;
    let first_line_h = px(prose_size * lh_ratio);
    let grab_active = block_drag.is_some();
    let heading_flash = writer.heading_flash.and_then(|(fpos, started)| {
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(started)
            .as_secs_f32();
        if elapsed >= 0.78 {
            None
        } else {
            let peak = if p.dark { 0.16 } else { 0.10 };
            let factor = if elapsed < 0.14 {
                (elapsed / 0.14).clamp(0.0, 1.0)
            } else {
                let fade = ((elapsed - 0.14) / 0.64).clamp(0.0, 1.0);
                (1.0 - fade) * (1.0 - fade)
            };
            Some((fpos, peak * factor))
        }
    });

    // Use `gap(0)` + per-unit padding so adjacent draggable-unit bounds touch edge-to-edge
    // with zero dead zones when moving the mouse vertically across blocks and list items.
    let mut column = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(0.))
        .child(ProseRootHook {
            writer: cx.entity(),
            layout: writer.prose_layout.clone(),
        });

    #[allow(clippy::too_many_arguments)]
    let wrap_unit = |unit_idx: usize,
                     block_index: usize,
                     _list_item_index: Option<usize>,
                     unit_pos: usize,
                     outer_mt: Pixels,
                     outer_mb: Pixels,
                     pad_y: Pixels,
                     handle_top: Pixels,
                     handle_h: Pixels,
                     dimmed: bool,
                     content_el: AnyElement,
                     cx: &mut Context<Writer>|
     -> AnyElement {
        let is_grabbed = block_drag
            .as_ref()
            .is_some_and(|d| d.from_index == unit_idx);
        let is_being_dragged = block_drag
            .as_ref()
            .is_some_and(|d| d.dragging && d.from_index == unit_idx);
        let show_drop_before = block_drag.as_ref().is_some_and(|d| {
            d.dragging
                && d.drop_before == unit_idx
                && d.drop_before != d.from_index
                && d.drop_before != d.from_index + 1
        });
        let show_drop_after_last = unit_idx + 1 == total_units
            && block_drag.as_ref().is_some_and(|d| {
                d.dragging && d.drop_before == total_units && d.from_index + 1 != total_units
            });
        // While dragging a unit, keep its `+` and `⋮⋮` visible (just like Notion / NSH);
        // otherwise show handles on the hovered unit.
        let fold = writer.heading_fold_state(block_index);
        let show_handle = fold != Some(true)
            && !writer.read_only
            && writer.slash.is_none()
            && sel_empty
            && if grab_active {
                is_grabbed
            } else {
                hovered_block == Some(unit_idx)
            };

        let drop_line = |at_bottom: bool| {
            div()
                .absolute()
                .left(px(-4.))
                .right(px(-4.))
                .when(!at_bottom, |d| d.top(px(-2.)))
                .when(at_bottom, |d| d.bottom(px(-2.)))
                .h(px(2.))
                .rounded_full()
                .bg(rgb(p.accent))
                .child(
                    div()
                        .absolute()
                        .left(px(-3.))
                        .top(px(-2.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(p.accent)),
                )
        };

        div()
            .id(("drag-unit", unit_idx))
            .relative()
            .w_full()
            .mt(outer_mt)
            .mb(outer_mb)
            .py(pad_y)
            .flex()
            .items_start()
            .child(BlockBoundsProbe {
                index: unit_idx,
                block_index,
                layout: writer.prose_layout.clone(),
            })
            .child(
                div()
                    .id(("block-handle", unit_idx))
                    .w(px(crate::desktop::writer::PROSE_GUTTER_WIDTH))
                    .h(handle_h)
                    .mt(handle_top)
                    .pr(px(10.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(1.))
                    .when(show_handle, |d| {
                        d.on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
                            .child(
                                div()
                                    .id(("blk-add", unit_idx))
                                    .role(Role::Button)
                                    .aria_label(
                                        crate::desktop::editor_i18n::current().handle_insert_below,
                                    )
                                    .size(px(21.))
                                    .rounded(px(5.))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(Hsla {
                                        a: 0.72,
                                        ..rgb(p.muted).into()
                                    })
                                    .hover(|s| s.bg(rgb(p.hover)).text_color(rgb(p.ink)))
                                    .tooltip(move |w, c| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            crate::desktop::editor_i18n::current()
                                                .handle_insert_slash,
                                        )
                                        .build(w, c)
                                    })
                                    .child(icon("plus").with_size(px(15.)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |s, _, w, c| {
                                            c.stop_propagation();
                                            s.block_drag = None;
                                            if !s.read_only && s.prose.insert_after_unit(unit_pos) {
                                                s.prose.insert_text("/");
                                                s.slash = Some(0);
                                                s.after_prose_edit(w, c);
                                            }
                                            s.focus(w, c);
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("blk-grip", unit_idx))
                                    .role(Role::Button)
                                    .aria_label(
                                        crate::desktop::editor_i18n::current().handle_drag_reorder,
                                    )
                                    .size(px(21.))
                                    .rounded(px(5.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(is_grabbed, |b| {
                                        #[cfg(target_os = "windows")]
                                        let b = b.cursor_pointer();
                                        #[cfg(not(target_os = "windows"))]
                                        let b = b.cursor_grabbing();
                                        b.bg(Hsla {
                                            a: if p.dark { 0.24 } else { 0.14 },
                                            ..rgb(p.accent).into()
                                        })
                                        .text_color(rgb(p.accent))
                                    })
                                    .when(!is_grabbed, |b| {
                                        #[cfg(target_os = "windows")]
                                        let b = b.cursor_pointer();
                                        #[cfg(not(target_os = "windows"))]
                                        let b = b.cursor_grab();
                                        b.text_color(Hsla {
                                            a: 0.72,
                                            ..rgb(p.muted).into()
                                        })
                                        .hover(|s| s.bg(rgb(p.hover)).text_color(rgb(p.ink)))
                                    })
                                    .tooltip(move |w, c| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            crate::desktop::editor_i18n::current()
                                                .handle_drag_reorder,
                                        )
                                        .build(w, c)
                                    })
                                    .child(icon("grip").with_size(px(15.)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |s, event: &MouseDownEvent, _, c| {
                                            c.stop_propagation();
                                            s.slash = None;
                                            s.block_drag = Some(BlockDrag {
                                                from_index: unit_idx,
                                                start_pos: event.position,
                                                current_pos: event.position,
                                                dragging: false,
                                                preview: s.prose.drag_unit_preview(unit_idx),
                                                drop_before: unit_idx,
                                            });
                                            c.notify();
                                        }),
                                    ),
                            )
                    })
                    .when_some(fold, |d, folded| {
                        let label = match (writer.english, folded) {
                            (true, true) => "Expand section",
                            (true, false) => "Collapse section",
                            (false, true) => "展开此节",
                            (false, false) => "折叠此节",
                        };
                        d.child(
                            div()
                                .id(("section-fold", block_index))
                                .role(Role::Button)
                                .aria_label(label)
                                .size(px(20.0))
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_color(rgb(if folded { p.accent } else { p.muted }))
                                .when(folded, |d| d.bg(rgb(p.accent_soft)))
                                .hover(|d| d.bg(rgb(p.hover)).text_color(rgb(p.ink)))
                                .tooltip(move |w, c| {
                                    gpui_kit::component::tooltip::Tooltip::new(label).build(w, c)
                                })
                                .child(
                                    icon(if folded { "chevron-right" } else { "chevron" })
                                        .with_size(px(13.)),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, w, c| {
                                        c.stop_propagation();
                                        s.toggle_heading_fold(block_index, w, c);
                                    }),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .when_some(
                        heading_flash.and_then(|(fpos, alpha)| {
                            (fpos >= unit_pos && fpos <= unit_pos + 1 && alpha > 0.002)
                                .then_some(alpha)
                        }),
                        |d, alpha| {
                            d.child(
                                div()
                                    .absolute()
                                    .top(px(-3.))
                                    .bottom(px(-3.))
                                    .left(px(-8.))
                                    .right(px(-8.))
                                    .rounded(px(8.))
                                    .bg(p.accent_soft_alpha(alpha)),
                            )
                        },
                    )
                    .when(is_grabbed, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-2.))
                                .bottom(px(-2.))
                                .left(px(-6.))
                                .right(px(-6.))
                                .rounded(px(6.))
                                .bg(Hsla {
                                    a: if p.dark {
                                        if is_being_dragged { 0.18 } else { 0.12 }
                                    } else if is_being_dragged {
                                        0.11
                                    } else {
                                        0.07
                                    },
                                    ..rgb(p.accent).into()
                                }),
                        )
                    })
                    .when(show_drop_before, |d| d.child(drop_line(false)))
                    .when(show_drop_after_last, |d| d.child(drop_line(true)))
                    .child(
                        div()
                            .w_full()
                            .when(dimmed, |d| d.opacity(0.32))
                            .child(content_el),
                    )
                    .when(fold == Some(true), |d| {
                        let hidden_count = writer.folds.hidden_block_count(block_index);
                        if hidden_count == 0 {
                            return d;
                        }
                        let pill_text = if writer.english {
                            format!("··· {hidden_count} blocks")
                        } else {
                            format!("··· {hidden_count} 块")
                        };
                        d.child(
                            div()
                                .id(("section-fold-pill", block_index))
                                .occlude()
                                .absolute()
                                .right(px(4.))
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .px(px(8.))
                                        .py(px(2.))
                                        .rounded(px(999.))
                                        .bg(rgb(p.accent_soft))
                                        .text_color(rgb(p.accent))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor_pointer()
                                        .hover(|h| h.bg(p.accent_soft_alpha(0.24)))
                                        .child(pill_text)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |s, _, w, c| {
                                                c.stop_propagation();
                                                s.toggle_heading_fold(block_index, w, c);
                                            }),
                                        ),
                                ),
                        )
                    }),
            )
            .into_any_element()
    };

    let effective_col = writer.prose_column_width();
    let estimate_block_h = |node: &Node| -> f32 {
        let name = node.ty().name();
        let col_px = effective_col.max(360.0);
        let chars_per_line = (col_px / (prose_size * 0.92)).max(18.0);
        let text_lines = |txt: &str| -> f32 {
            if txt.is_empty() {
                return 1.0;
            }
            txt.split('\n')
                .map(|line| {
                    let w: f32 = line
                        .chars()
                        .map(|c| if c.is_ascii() { 0.56 } else { 1.0 })
                        .sum();
                    (w / chars_per_line).ceil().max(1.0)
                })
                .sum::<f32>()
                .max(1.0)
        };
        match name {
            "heading" => {
                let level = node
                    .attrs()
                    .get("level")
                    .and_then(Value::as_u64)
                    .unwrap_or(2);
                let mt = match level {
                    1 => 28.0,
                    2 => 22.0,
                    3 => 16.0,
                    _ => 12.0,
                };
                let scale = match level {
                    1 => 1.85,
                    2 => 1.44,
                    3 => 1.22,
                    4 => 1.08,
                    5 => 1.02,
                    _ => 0.96,
                };
                mt + text_lines(&estimate_text(node)) * prose_size * scale * 1.32 + 6.0
            }
            "codeBlock" => {
                let raw = node.attrs().get("raw").and_then(Value::as_str);
                if raw == Some("html") {
                    84.0
                } else {
                    let lines = estimate_text(node).lines().count().max(1) as f32;
                    lines * (prose_size * 0.88 * 1.55) + 46.0
                }
            }
            "bulletList" | "orderedList" | "taskList" => {
                let mut sum = 6.0;
                for i in 0..node.child_count() {
                    let item = node.child(i);
                    sum += text_lines(&item.text_content()) * prose_size * lh_ratio + 6.0;
                }
                sum.max(32.0)
            }
            "table" => (node.child_count().max(1) as f32) * 36.0 + 24.0,
            "horizontalRule" => 29.0,
            "blockquote" => text_lines(&node.text_content()) * prose_size * lh_ratio + 20.0,
            _ => text_lines(&estimate_text(node)) * prose_size * lh_ratio + 13.0,
        }
    };

    // Viewport virtualization for large documents (> VIRTUALIZE_THRESHOLD top-level blocks).
    let (vis_start, vis_end, top_spacer_h, bottom_spacer_h) = {
        let mut layout = writer.prose_layout.borrow_mut();
        layout.total_blocks = total_blocks;
        if total_blocks <= VIRTUALIZE_THRESHOLD {
            if layout.measured_heights.len() != total_blocks {
                layout.measured_heights.resize(total_blocks, 0.0);
            }
            (0, total_blocks, 0.0_f32, 0.0_f32)
        } else {
            let metrics = (prose_size, effective_col.round());
            let width_changed = layout.cached_metrics.1 != metrics.1;
            if layout.cached_metrics != metrics || layout.measured_heights.len() != total_blocks {
                layout.reconcile_measured_heights(metrics, total_blocks, active_top);
                for (i, h) in layout.measured_heights.iter_mut().enumerate() {
                    if *h <= 0.0 {
                        *h = estimate_block_h(doc.child(i));
                    }
                }
            }
            let (view_h, overscan) =
                virtual_viewport(writer.scroll.bounds().size.height, window_height);
            let heights = writer.folds.heights(&layout.measured_heights);
            let mut scroll_y = f32::from(-writer.scroll.offset().y).max(0.0);
            if width_changed && scroll_y > 0.0 {
                scroll_y = reflow_window_top(scroll_y, heights.iter().sum(), view_h);
            }
            // If caret/search reveal targets a block outside the current virtualized window,
            // shift the scroll offset immediately on this frame so it renders with zero lag.
            if writer.reveal && active_top < total_blocks {
                let target_y: f32 = heights[..active_top].iter().sum();
                if target_y < (scroll_y - overscan * 0.5).max(0.0)
                    || target_y > scroll_y + view_h + overscan * 0.5
                {
                    scroll_y = (target_y - view_h * 0.35).max(0.0);
                    writer.scroll.set_offset(point(px(0.), px(-scroll_y)));
                }
            }
            let range = virtual_block_window(&heights, scroll_y, view_h, overscan);
            drop(heights);
            layout.last_virtual_scroll_y = scroll_y;
            range
        }
    };

    if top_spacer_h > 0.5 {
        column = column.child(div().w_full().h(px(top_spacer_h)).flex_shrink_0());
    }

    let (mut pos, mut unit_idx) = writer
        .prose_layout
        .borrow_mut()
        .block_start(&writer.prose, vis_start);
    let mut code_idx = 0usize;
    let mut task_idx = 0usize;
    let mut table_idx = 0usize;
    for child_index in vis_start..vis_end {
        if writer.folds.hidden(child_index) {
            let child = doc.child(child_index);
            pos += child.node_size();
            unit_idx += crate::prose_engine::ProseEngine::drag_units_for_block(child);
            continue;
        }
        let child = doc.child(child_index).clone();
        let node_pos = pos;
        let node_size = child.node_size();
        let dimmed =
            writer.paragraph_focus && writer.caret_placed && !is_empty && child_index != active_top;
        let name = child.ty().name();

        if name == "bulletList" || name == "orderedList" {
            // Render each direct list item as its own independently hoverable & draggable unit!
            let ordered = name == "orderedList";
            let start_num = child
                .attrs()
                .get("start")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            let item_count = child.child_count();
            let mut item_pos = node_pos + 1;
            let item_ctx = BlockCtx {
                dimmed: false,
                task_done: false,
                in_quote: false,
                in_table: false,
                in_table_header: false,
                list_depth: 1,
                active_table_pos,
                show_empty_placeholder: false,
                hide_prefix_bytes: 0,
            };
            for i in 0..item_count {
                let item = child.child(i).clone();
                let item_sz = item.node_size();
                let marker = if ordered {
                    format!("{}.", start_num + i as u64)
                } else {
                    "•".to_owned()
                };
                let mut item_body = div().flex_1().min_w_0().flex().flex_col().gap(px(2.));
                let mut ipos = item_pos + 1;
                for j in 0..item.child_count() {
                    let sub = item.child(j).clone();
                    let ssz = sub.node_size();
                    item_body = item_body.child(render_block_node(
                        writer,
                        &sub,
                        ipos,
                        item_ctx,
                        &mut code_idx,
                        &mut task_idx,
                        &mut table_idx,
                        cx,
                    ));
                    ipos += ssz;
                }
                let item_el = div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .pl(px(4.))
                    .child(
                        div()
                            .w(px(20.))
                            .h(first_line_h)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .text_size(px(if ordered {
                                prose_size * 0.94
                            } else {
                                prose_size * 1.05
                            }))
                            .text_color(Hsla {
                                a: if ordered { 0.72 } else { 0.84 },
                                ..rgb(if ordered { p.muted } else { p.ink }).into()
                            })
                            .child(marker),
                    )
                    .child(item_body)
                    .into_any_element();
                let mt = if i == 0 { px(3.) } else { px(0.) };
                let mb = if i + 1 == item_count { px(3.) } else { px(0.) };
                let row = wrap_unit(
                    unit_idx,
                    child_index,
                    Some(i),
                    item_pos,
                    mt,
                    mb,
                    px(1.5),
                    px(0.),
                    px((prose_size * lh_ratio + 2.).max(28.)),
                    dimmed,
                    item_el,
                    cx,
                );
                column = column.child(row);
                unit_idx += 1;
                item_pos += item_sz;
            }
            pos += node_size;
            continue;
        }

        if name == "taskList" {
            // Render each direct task item as its own independently hoverable & draggable unit!
            let item_count = child.child_count();
            let mut item_pos = node_pos + 1;
            for i in 0..item_count {
                let item = child.child(i).clone();
                let item_sz = item.node_size();
                let my_task_id = task_idx;
                task_idx += 1;
                let checked = item
                    .attrs()
                    .get("checked")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let item_ctx = BlockCtx {
                    dimmed: false,
                    task_done: checked,
                    in_quote: false,
                    in_table: false,
                    in_table_header: false,
                    list_depth: 1,
                    active_table_pos,
                    show_empty_placeholder: false,
                    hide_prefix_bytes: 0,
                };
                let mut item_body = div().flex_1().min_w_0().flex().flex_col().gap(px(2.));
                let mut ipos = item_pos + 1;
                for j in 0..item.child_count() {
                    let sub = item.child(j).clone();
                    let ssz = sub.node_size();
                    let sub_ctx = BlockCtx {
                        task_done: checked && sub.ty().name() == "paragraph",
                        ..item_ctx
                    };
                    item_body = item_body.child(render_block_node(
                        writer,
                        &sub,
                        ipos,
                        sub_ctx,
                        &mut code_idx,
                        &mut task_idx,
                        &mut table_idx,
                        cx,
                    ));
                    ipos += ssz;
                }
                let toggle_pos = item_pos;
                let item_el = div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
                            .h(first_line_h)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .child(
                                Button::new(("task", my_task_id))
                                    .ghost()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .p(px(0.))
                                    .rounded(px(5.))
                                    .accessibility_label(if checked {
                                        crate::desktop::editor_i18n::current().task_mark_incomplete
                                    } else {
                                        crate::desktop::editor_i18n::current().task_mark_complete
                                    })
                                    .child(
                                        div()
                                            .size(px(16.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .border_1()
                                            .border_color(if checked {
                                                rgb(p.accent).into()
                                            } else {
                                                Palette::hsla_alpha(
                                                    p.muted,
                                                    if p.dark { 0.65 } else { 0.55 },
                                                )
                                            })
                                            .when(checked, |d| {
                                                d.bg(rgb(p.accent)).text_color(rgb(p.on_accent()))
                                            })
                                            .rounded(px(4.5))
                                            .when(checked, |d| {
                                                d.child(icon("check").with_size(px(12.)))
                                            }),
                                    )
                                    .on_click(cx.listener(move |s, _, w, c| {
                                        if !s.read_only && s.prose.toggle_task_at(toggle_pos) {
                                            s.after_prose_edit(w, c);
                                        }
                                        s.focus(w, c);
                                    })),
                            ),
                    )
                    .child(item_body)
                    .into_any_element();
                let mt = if i == 0 { px(3.) } else { px(0.) };
                let mb = if i + 1 == item_count { px(3.) } else { px(0.) };
                let row = wrap_unit(
                    unit_idx,
                    child_index,
                    Some(i),
                    item_pos,
                    mt,
                    mb,
                    px(1.5),
                    px(0.),
                    px((prose_size * lh_ratio + 2.).max(28.)),
                    dimmed,
                    item_el,
                    cx,
                );
                column = column.child(row);
                unit_idx += 1;
                item_pos += item_sz;
            }
            pos += node_size;
            continue;
        }

        // Pure structural HTML wrappers (`<div align="center">`, `</div>`, comments)
        // take zero visual space when not being edited, so they never leave blank gaps.
        if name == "codeBlock" && child.attrs().get("raw").and_then(Value::as_str) == Some("html") {
            let sel = writer.prose.selection();
            let editing_raw = writer.caret_placed
                && !writer.read_only
                && sel.from() >= node_pos
                && sel.to() <= node_pos + node_size;
            if !editing_raw
                && !crate::desktop::html_preview::html_has_visible_content(&child.text_content())
            {
                unit_idx += 1;
                pos += node_size;
                continue;
            }
        }

        // Non-list top-level block: 1 draggable unit with exact first-line handle centering.
        let (outer_mt, handle_top, handle_h) = match name {
            "heading" => {
                let level = child
                    .attrs()
                    .get("level")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as u8;
                let mt = if child_index == 0 {
                    px(0.)
                } else {
                    match level {
                        1 => px(28.),
                        2 => px(22.),
                        3 => px(16.),
                        _ => px(12.),
                    }
                };
                let scale = match level {
                    1 => 1.85,
                    2 => 1.44,
                    3 => 1.22,
                    4 => 1.08,
                    5 => 1.02,
                    _ => 0.96,
                };
                let lh_mult = match level {
                    1 => 1.28,
                    2 => 1.32,
                    3 => 1.36,
                    _ => 1.42,
                };
                let first_h = (prose_size * scale * lh_mult).max(28.);
                (mt, px(0.), px(first_h))
            }
            "blockquote" => (px(0.), px(4.), px((prose_size * lh_ratio).max(28.))),
            "codeBlock" | "table" => (px(6.), px(8.), px(32.)),
            "horizontalRule" => (px(0.), px(0.), px(29.)),
            _ => (px(0.), px(0.), px((prose_size * lh_ratio + 2.).max(28.))),
        };

        let is_active_empty_para = !writer.read_only
            && name == "paragraph"
            && child.content().size() == 0
            && (is_empty || (sel_empty && sel_head == node_pos + 1));

        let block_el = render_block_node(
            writer,
            &child,
            node_pos,
            BlockCtx {
                dimmed: false,
                task_done: false,
                in_quote: false,
                in_table: false,
                in_table_header: false,
                list_depth: 0,
                active_table_pos,
                show_empty_placeholder: is_active_empty_para,
                hide_prefix_bytes: 0,
            },
            &mut code_idx,
            &mut task_idx,
            &mut table_idx,
            cx,
        );

        let para_pad_y = (prose_size * 0.42).clamp(5.5, 10.5);
        let row = wrap_unit(
            unit_idx,
            child_index,
            None,
            node_pos,
            outer_mt,
            px(0.),
            px(if name == "paragraph" { para_pad_y } else { 2.5 }),
            handle_top,
            handle_h,
            dimmed,
            block_el,
            cx,
        );
        column = column.child(row);
        unit_idx += 1;
        pos += node_size;
    }

    if bottom_spacer_h > 0.5 {
        column = column.child(div().w_full().h(px(bottom_spacer_h)).flex_shrink_0());
    }

    column = column.child(ProseTailHook {
        writer: cx.entity(),
        layout: writer.prose_layout.clone(),
    });

    column.into_any_element()
}
