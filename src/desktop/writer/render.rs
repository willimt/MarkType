//! Top-level GPUI `Render` implementation for `Writer` (action wiring, canvas, and slash menu).

use super::actions::Underline;
use super::actions::*;
use super::blocks_catalog::{BLOCKS, localized_block_group, localized_block_title};
use super::source_surface::{Surface, selection_rects};
use super::{Changed, Writer, resolve_column_layout};
use crate::desktop::assets::icon;
use crate::desktop::controls::IconButton;
use crate::desktop::theme::RADIUS_XL;
use crate::mv_core::document::Selection;
use crate::mv_core::markdown::Block;
use gpui_kit::{
    base::motion::{Presence, Transition},
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
        scroll::ScrollableElement,
    },
    prelude::*,
    *,
};
use std::time::Duration;

impl Render for Writer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_folds();
        if let Some(anim) = self.scroll_anim {
            let now = cx.background_executor().now();
            let elapsed = now.saturating_duration_since(anim.started_at);
            let raw_t = if cx.reduce_motion() || anim.duration.is_zero() {
                1.0
            } else {
                (elapsed.as_secs_f32() / anim.duration.as_secs_f32()).clamp(0.0, 1.0)
            };
            // Quartic ease-out: decisive glide start, feather-soft landing
            let ease = 1.0 - (1.0 - raw_t).powi(4);
            let max_y = f32::from(self.scroll.max_offset().y).abs();
            let target = anim.target_y.clamp(0.0, max_y);
            let y = (anim.start_y + (target - anim.start_y) * ease).clamp(0.0, max_y);
            self.scroll.set_offset(point(px(0.), px(-y)));
            if raw_t < 1.0 {
                window.request_animation_frame();
            } else {
                self.scroll_anim = None;
            }
        }
        if let Some((_, started)) = self.heading_flash {
            let elapsed = cx
                .background_executor()
                .now()
                .saturating_duration_since(started)
                .as_secs_f32();
            if elapsed < 0.78 && !cx.reduce_motion() {
                window.request_animation_frame();
            } else {
                self.heading_flash = None;
            }
        }
        let p = self.palette;
        let mut root = div()
            .id("writer")
            .role(Role::MultilineTextInput)
            .aria_label(crate::desktop::editor_i18n::strings(self.english).canvas_aria)
            .key_context(if self.input_blocked {
                "MarkTypeWriterBlocked"
            } else {
                "MarkTypeWriter"
            })
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .min_h_0()
            .on_action(cx.listener(|s, _: &Left, w, c| s.move_horizontal(false, false, w, c)))
            .on_action(cx.listener(|s, _: &Right, w, c| s.move_horizontal(true, false, w, c)))
            .on_action(cx.listener(|s, _: &SelectLeft, w, c| s.move_horizontal(false, true, w, c)))
            .on_action(cx.listener(|s, _: &SelectRight, w, c| s.move_horizontal(true, true, w, c)))
            .on_action(cx.listener(|s, _: &Up, w, c| s.move_vertical(false, false, w, c)))
            .on_action(cx.listener(|s, _: &Down, w, c| s.move_vertical(true, false, w, c)))
            .on_action(cx.listener(|s, _: &SelectUp, w, c| s.move_vertical(false, true, w, c)))
            .on_action(cx.listener(|s, _: &SelectDown, w, c| s.move_vertical(true, true, w, c)))
            .on_action(cx.listener(|s, _: &Home, w, c| s.line_edge(false, false, false, w, c)))
            .on_action(cx.listener(|s, _: &End, w, c| s.line_edge(true, false, false, w, c)))
            .on_action(cx.listener(|s, _: &SelectHome, w, c| s.line_edge(false, true, false, w, c)))
            .on_action(cx.listener(|s, _: &SelectEnd, w, c| s.line_edge(true, true, false, w, c)))
            .on_action(
                cx.listener(|s, _: &DocumentHome, w, c| s.line_edge(false, false, true, w, c)),
            )
            .on_action(cx.listener(|s, _: &DocumentEnd, w, c| s.line_edge(true, false, true, w, c)))
            .on_action(
                cx.listener(|s, _: &SelectDocumentHome, w, c| s.line_edge(false, true, true, w, c)),
            )
            .on_action(
                cx.listener(|s, _: &SelectDocumentEnd, w, c| s.line_edge(true, true, true, w, c)),
            )
            .on_action(cx.listener(|s, _: &PageUp, w, c| s.move_page(false, false, w, c)))
            .on_action(cx.listener(|s, _: &PageDown, w, c| s.move_page(true, false, w, c)))
            .on_action(cx.listener(|s, _: &SelectPageUp, w, c| s.move_page(false, true, w, c)))
            .on_action(cx.listener(|s, _: &SelectPageDown, w, c| s.move_page(true, true, w, c)))
            .on_action(cx.listener(|s, _: &SelectAll, w, c| {
                if s.uses_prose_canvas() {
                    if s.selected_card_pos().is_some() {
                        if !s.block_select_all_armed {
                            // 1st Ctrl+A while a visual block (math/diagram/image) is selected:
                            // keep ONLY this block selected so Ctrl+C copies just this block,
                            // rather than jumping up to select an unrelated heading/paragraph.
                            s.block_select_all_armed = true;
                            c.notify();
                            return;
                        }
                        // 2nd Ctrl+A escalates to full-document selection (keep viewport steady).
                        s.selected_card = None;
                        s.block_select_all_armed = false;
                        s.prose.select_all();
                        s.prose_overlay_dirty = true;
                        s.changed(w, c);
                        s.reveal = false;
                        return;
                    }
                    s.prose.select_all_progressive();
                    s.prose_overlay_dirty = true;
                    s.changed(w, c);
                    s.reveal = false;
                    return;
                }
                s.selected_card = None;
                s.block_select_all_armed = false;
                s.editor.cancel_composition();
                let len = s.editor.text().len();
                let _ = s.editor.select(Selection {
                    anchor: 0,
                    head: len,
                });
                s.changed(w, c);
                s.reveal = false;
            }))
            .on_action(cx.listener(|s, _: &Backspace, w, c| {
                if s.guard_fold_deletion(Some(false), c) {
                    return;
                }
                if !s.read_only {
                    if let Some(img_pos) = s.take_selected_card() {
                        if s.is_prose_mode() && s.prose.delete_block_at(img_pos) {
                            s.after_prose_edit(w, c);
                        } else {
                            c.notify();
                        }
                        return;
                    }
                    if s.is_prose_mode() {
                        // First Backspace below an image selects it; second press deletes it.
                        if let Some(img_pos) = s.prose.adjacent_image_block(false) {
                            s.slash = None;
                            s.selected_card = Some(s.card_target(img_pos));
                            c.notify();
                            return;
                        }
                        if s.prose.delete_backward() {
                            s.after_prose_edit(w, c);
                        }
                        return;
                    }
                    s.caret_placed = true;
                    s.editor.delete(false);
                    s.changed(w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &Delete, w, c| {
                if s.guard_fold_deletion(Some(true), c) {
                    return;
                }
                if !s.read_only {
                    if let Some(img_pos) = s.take_selected_card() {
                        if s.is_prose_mode() && s.prose.delete_block_at(img_pos) {
                            s.after_prose_edit(w, c);
                        } else {
                            c.notify();
                        }
                        return;
                    }
                    if s.is_prose_mode() {
                        // First Delete above an image selects it; second press deletes it.
                        if let Some(img_pos) = s.prose.adjacent_image_block(true) {
                            s.slash = None;
                            s.selected_card = Some(s.card_target(img_pos));
                            c.notify();
                            return;
                        }
                        if s.prose.delete_forward() {
                            s.after_prose_edit(w, c);
                        }
                        return;
                    }
                    s.caret_placed = true;
                    s.editor.delete(true);
                    s.changed(w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &WordLeft, w, c| {
                s.caret_placed = true;
                if s.uses_prose_canvas() {
                    let rev_before = s.prose.revision();
                    s.prose.word_move(false, false);
                    s.finish_prose_navigation(rev_before, w, c);
                    return;
                }
                s.editor.word_move(false, false);
                s.changed(w, c);
            }))
            .on_action(cx.listener(|s, _: &WordRight, w, c| {
                s.caret_placed = true;
                if s.uses_prose_canvas() {
                    let rev_before = s.prose.revision();
                    s.prose.word_move(true, false);
                    s.finish_prose_navigation(rev_before, w, c);
                    return;
                }
                s.editor.word_move(true, false);
                s.changed(w, c);
            }))
            .on_action(cx.listener(|s, _: &SelectWordLeft, w, c| {
                s.caret_placed = true;
                if s.uses_prose_canvas() {
                    s.prose.word_move(false, true);
                    s.prose_overlay_dirty = true;
                    s.changed(w, c);
                    return;
                }
                s.editor.word_move(false, true);
                s.changed(w, c);
            }))
            .on_action(cx.listener(|s, _: &SelectWordRight, w, c| {
                s.caret_placed = true;
                if s.uses_prose_canvas() {
                    s.prose.word_move(true, true);
                    s.prose_overlay_dirty = true;
                    s.changed(w, c);
                    return;
                }
                s.editor.word_move(true, true);
                s.changed(w, c);
            }))
            .on_action(cx.listener(|s, _: &DeleteWordBackward, w, c| {
                if s.guard_fold_deletion(Some(false), c) {
                    return;
                }
                if !s.read_only {
                    if s.is_prose_mode() {
                        if s.prose.delete_word(false) {
                            s.after_prose_edit(w, c);
                        }
                        return;
                    }
                    s.caret_placed = true;
                    s.editor.delete_word(false);
                    s.changed(w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &DeleteWordForward, w, c| {
                if s.guard_fold_deletion(Some(true), c) {
                    return;
                }
                if !s.read_only {
                    if s.is_prose_mode() {
                        if s.prose.delete_word(true) {
                            s.after_prose_edit(w, c);
                        }
                        return;
                    }
                    s.caret_placed = true;
                    s.editor.delete_word(true);
                    s.changed(w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &DeleteToLineStart, w, c| {
                if !s.guard_fold_deletion(Some(false), c) {
                    s.delete_to_line_edge(false, w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &DeleteToLineEnd, w, c| {
                if !s.guard_fold_deletion(Some(true), c) {
                    s.delete_to_line_edge(true, w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &DeleteBlock, w, c| {
                if !s.guard_fold_deletion(None, c) {
                    s.delete_active_block(w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &Enter, w, c| s.enter(w, c)))
            .on_action(cx.listener(|s, _: &Tab, w, c| {
                if s.slash.is_some() || (s.wiki_suggest.is_some() && !s.wiki_choices().is_empty()) {
                    s.enter(w, c)
                } else if !s.read_only {
                    if s.is_prose_mode() {
                        let spaces = if s.tab_size == 4 { "    " } else { "  " };
                        let handled = s.prose.handle_key("Tab") || s.prose.insert_text(spaces);
                        if handled {
                            s.after_prose_edit(w, c);
                        }
                        return;
                    }
                    s.caret_placed = true;
                    if !s.editor.table_tab(false) {
                        s.editor.indent(false, s.tab_size);
                    }
                    s.changed(w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &Outdent, w, c| {
                if !s.read_only {
                    if s.is_prose_mode() {
                        let handled = s.prose.handle_key("Shift-Tab")
                            || s.prose.outdent_line(s.tab_size as usize);
                        if handled {
                            s.after_prose_edit(w, c);
                        }
                        return;
                    }
                    s.caret_placed = true;
                    if !s.editor.table_tab(true) {
                        s.editor.indent(true, s.tab_size);
                    }
                    s.changed(w, c);
                }
            }))
            .on_action(cx.listener(|s, _: &ToggleTask, w, c| {
                if !s.read_only {
                    if s.is_prose_mode() {
                        if s.prose.toggle_current_task() {
                            s.after_prose_edit(w, c);
                        }
                        return;
                    }
                    if let Block::List {
                        task: Some((range, _)),
                        ..
                    } = s.editor.block_at(s.editor.selection().head)
                    {
                        let _ = s.editor.toggle_task(range);
                        s.changed(w, c);
                    }
                }
            }))
            .on_action(cx.listener(|s, _: &Escape, w, c| {
                let had_table_picker = std::mem::take(&mut s.table_picker);
                let dismissed_link_pop = if !s.read_only
                    && s.is_prose_mode()
                    && s.caret_placed
                    && s.prose.selection().empty()
                    && s.link_popover_dismissed_at != Some(s.prose.selection().from())
                    && s.prose.active_link_span().is_some()
                {
                    s.link_popover_dismissed_at = Some(s.prose.selection().from());
                    true
                } else {
                    false
                };
                if s.image_resize.take().is_some() {
                    c.notify();
                    return;
                }
                let had_transient = had_table_picker
                    | dismissed_link_pop
                    | s.slash.take().is_some()
                    | s.wiki_suggest.take().is_some()
                    | s.block_drag.take().is_some()
                    | s.selected_card.take().is_some()
                    | s.editor.cancel_composition();
                let exited_raw = if s.caret_placed && s.prose.in_raw_block() {
                    s.caret_placed = false;
                    true
                } else {
                    false
                };
                s.prose.cancel_preedit();
                if had_transient || exited_raw {
                    s.changed(w, c);
                } else {
                    c.propagate();
                }
            }))
            .on_action(cx.listener(|s, _: &Copy, w, c| s.copy(false, w, c)))
            .on_action(cx.listener(|s, _: &Cut, w, c| s.copy(true, w, c)))
            .on_action(cx.listener(|s, _: &Paste, w, c| s.paste_from_clipboard(false, w, c)))
            .on_action(cx.listener(|s, _: &Undo, w, c| s.history(false, w, c)))
            .on_action(cx.listener(|s, _: &Redo, w, c| s.history(true, w, c)))
            .on_action(cx.listener(|s, _: &Bold, w, c| s.format("**", w, c)))
            .on_action(cx.listener(|s, _: &Italic, w, c| s.format("*", w, c)))
            .on_action(cx.listener(|s, _: &EditLink, _, c| {
                if !s.read_only && !s.input_blocked {
                    c.emit(Changed::Link);
                }
            }))
            .on_action(cx.listener(|s, _: &Underline, w, c| s.format("<u>", w, c)))
            .on_action(cx.listener(|s, _: &Strike, w, c| s.format("~~", w, c)))
            .on_action(cx.listener(|s, _: &Highlight, w, c| s.format("==", w, c)))
            .on_action(cx.listener(|s, _: &InlineCode, w, c| s.format("`", w, c)));
        root = root
            .on_action(cx.listener(|s, _: &Paragraph, w, c| s.block(0, w, c)))
            .on_action(cx.listener(|s, _: &HeadingOne, w, c| s.block(1, w, c)))
            .on_action(cx.listener(|s, _: &HeadingTwo, w, c| s.block(2, w, c)))
            .on_action(cx.listener(|s, _: &HeadingThree, w, c| s.block(3, w, c)))
            .on_action(cx.listener(|s, _: &HeadingFour, w, c| s.heading_level(4, w, c)))
            .on_action(cx.listener(|s, _: &HeadingFive, w, c| s.heading_level(5, w, c)))
            .on_action(cx.listener(|s, _: &HeadingSix, w, c| s.heading_level(6, w, c)))
            .on_action(cx.listener(|s, _: &MoveBlockUp, w, c| s.move_active_block(true, w, c)))
            .on_action(cx.listener(|s, _: &MoveBlockDown, w, c| s.move_active_block(false, w, c)))
            .on_action(
                cx.listener(|s, _: &DuplicateBlockUp, w, c| s.duplicate_active_block(true, w, c)),
            )
            .on_action(
                cx.listener(|s, _: &DuplicateBlockDown, w, c| {
                    s.duplicate_active_block(false, w, c)
                }),
            )
            .on_action(
                cx.listener(|s, _: &PastePlainText, w, c| s.paste_from_clipboard(true, w, c)),
            );
        let pad_top = if self.typewriter && !self.read_only {
            px(240.)
        } else {
            px(48.)
        };
        let resize = self.image_resize.filter(|drag| drag.valid_for(self));
        let pad_bottom = if self.typewriter && !self.read_only {
            px(320.)
        } else {
            px(200.)
        } + px(resize.map_or(0., |drag| drag.scroll_reserve()));
        let is_prose_canvas = self.uses_prose_canvas();
        let is_prose = self.is_prose_mode();
        let canvas_empty = if is_prose_canvas {
            self.prose.is_empty()
        } else {
            self.editor.document.source().is_empty()
        };
        let canvas_body = if is_prose_canvas {
            crate::desktop::prose_view::render_prose_canvas(self, window.viewport_size().height, cx)
        } else {
            Surface {
                writer: cx.entity(),
            }
            .into_any_element()
        };
        let (max_box_w, pad_left, pad_right) =
            resolve_column_layout(self.column, is_prose_canvas, self.viewport.width);
        let optical_shift = self.viewport.column_shift(max_box_w);
        root = root
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_mouse_up))
            .child(
                div()
                    .id("writer-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(cx.listener(|s, _, _, c| {
                        s.scroll_anim = None;
                        let cur_y = f32::from(-s.scroll.offset().y).max(0.0);
                        let needs_prose_refresh = {
                            let layout = s.prose_layout.borrow();
                            layout.is_virtualized()
                                && (cur_y - layout.last_virtual_scroll_y).abs() >= 240.0
                        };
                        let needs_source_refresh = {
                            let sv = s.source_virtual.borrow();
                            s.editor.source_mode()
                                && sv.is_virtualized()
                                && (cur_y - sv.last_virtual_scroll_y).abs() >= 240.0
                        };
                        if needs_prose_refresh || needs_source_refresh {
                            c.notify();
                        }
                    }))
                    .on_hover(cx.listener(|s, hovered: &bool, _, c| {
                        if !*hovered && s.block_drag.is_none() && s.hovered_block.is_some() {
                            s.hovered_block = None;
                            c.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                    .on_key_down(cx.listener(|s, ev: &KeyDownEvent, _, c| {
                        if !s.read_only {
                            return;
                        }
                        let m = &ev.keystroke.modifiers;
                        if m.control || m.platform || m.alt {
                            return;
                        }
                        let key = ev.keystroke.key.as_str();
                        let is_edit_key = matches!(key, "backspace" | "delete" | "enter")
                            || ev
                                .keystroke
                                .key_char
                                .as_deref()
                                .is_some_and(|ch| !ch.is_empty() && ch != " ");
                        if is_edit_key {
                            c.emit(Changed::ReadOnlyHint);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|_, event: &MouseDownEvent, _, c| {
                            c.emit(Changed::ContextMenu(event.position));
                        }),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .when(optical_shift > 0.5, |d| d.pr(px(optical_shift * 2.0)))
                            .when(optical_shift < -0.5, |d| d.pl(px((-optical_shift) * 2.0)))
                            .child(
                                div()
                                    .w_full()
                                    .when_some(max_box_w, |d, w| d.max_w(px(w)))
                                    .pl(px(pad_left))
                                    .pr(px(pad_right))
                                    .pt(pad_top)
                                    .pb(pad_bottom)
                                    .when(self.block_drag.is_some(), |d| {
                                        #[cfg(target_os = "windows")]
                                        {
                                            d.cursor_pointer()
                                        }
                                        #[cfg(not(target_os = "windows"))]
                                        {
                                            d.cursor_grabbing()
                                        }
                                    })
                                    .when(self.block_drag.is_none(), |d| {
                                        d.when(self.hovered_link, |d| d.cursor_pointer())
                                            .when(!self.hovered_link, |d| d.cursor_text())
                                    })
                                    .child(canvas_body)
                                    .when(
                                        canvas_empty && !self.read_only && self.slash.is_none(),
                                        |d| {
                                            let kbd = |key: &'static str, label: &'static str| {
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .px(px(6.))
                                                            .py(px(2.))
                                                            .rounded(px(5.))
                                                            .bg(rgb(p.rail()))
                                                            .border_1()
                                                            .border_color(rgb(p.edge()))
                                                            .font_family(
                                                                cx.theme().mono_font_family.clone(),
                                                            )
                                                            .text_size(px(11.))
                                                            .text_color(rgb(p.muted))
                                                            .child(key),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .text_color(Hsla {
                                                                a: 0.72,
                                                                ..rgb(p.muted).into()
                                                            })
                                                            .child(label),
                                                    )
                                            };
                                            d.child(
                                                div()
                                                    .mt(px(28.))
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap(px(18.))
                                                    .child(kbd(
                                                        "/",
                                                        crate::desktop::editor_i18n::strings(
                                                            self.english,
                                                        )
                                                        .hint_slash_insert,
                                                    ))
                                                    .child(kbd(
                                                        if cfg!(target_os = "macos") {
                                                            "⌘P"
                                                        } else {
                                                            "Ctrl+P"
                                                        },
                                                        crate::desktop::editor_i18n::strings(
                                                            self.english,
                                                        )
                                                        .hint_command_palette,
                                                    ))
                                                    .child(kbd(
                                                        "F8",
                                                        crate::desktop::editor_i18n::strings(
                                                            self.english,
                                                        )
                                                        .hint_focus,
                                                    ))
                                                    .child(kbd(
                                                        "F9",
                                                        crate::desktop::editor_i18n::strings(
                                                            self.english,
                                                        )
                                                        .hint_typewriter,
                                                    )),
                                            )
                                        },
                                    ),
                            ),
                    ),
            );
        let viewport = self.scroll.bounds();
        if is_prose_canvas {
            if is_prose {
                if self.prose.selection().empty() {
                    self.bubble_color_open = false;
                }
                self.ensure_color_pickers(window, cx);
            }
            if let Some(bubble) =
                crate::desktop::prose_view::render_prose_bubble_menu(self, viewport, window, cx)
            {
                root = root.child(bubble);
            }
            if let Some(link_pop) =
                crate::desktop::prose_view::render_prose_link_popover(self, viewport, window, cx)
            {
                root = root.child(link_pop);
            }
            if is_prose
                && let Some(ghost) =
                    crate::desktop::prose_view::render_block_drag_ghost(self, viewport)
            {
                root = root.child(ghost);
            }
            if let Some(drag) = resize {
                root = root.child(drag.feedback(viewport, self.palette, cx));
            }
        } else {
            for row in self.layout.iter().filter(|r| {
                r.origin.y + r.height >= viewport.top() && r.origin.y < viewport.bottom()
            }) {
                if let Block::List {
                    task: Some((range, checked)),
                    ..
                } = &row.block
                {
                    let range = range.clone();
                    let checked = *checked;
                    let box_top = row.origin.y - viewport.top() + (row.line_height - px(32.)) / 2.;
                    root = root.child(
                        Button::new(("task", range.start))
                            .ghost()
                            .w(px(32.))
                            .h(px(32.))
                            .rounded(px(6.))
                            .absolute()
                            .left(row.origin.x - viewport.left() - px(36.))
                            .top(box_top)
                            .accessibility_label(if checked {
                                crate::desktop::editor_i18n::strings(self.english)
                                    .task_mark_incomplete
                            } else {
                                crate::desktop::editor_i18n::strings(self.english)
                                    .task_mark_complete
                            })
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .border_1()
                                    .border_color(rgb(if checked { p.accent } else { p.muted }))
                                    .when(checked, |d| {
                                        d.bg(rgb(p.accent)).text_color(rgb(p.on_accent()))
                                    })
                                    .rounded(px(4.5))
                                    .when(checked, |d| d.child(icon("check").with_size(px(12.)))),
                            )
                            .on_click(cx.listener(move |s, _, w, c| {
                                if !s.read_only {
                                    let _ = s.editor.toggle_task(range.clone());
                                    s.changed(w, c);
                                }
                                s.focus(w, c);
                            })),
                    );
                }
                if let Block::Code {
                    index,
                    language,
                    first: true,
                } = &row.block
                {
                    let index = *index;
                    let label = if language.is_empty() {
                        crate::desktop::editor_i18n::strings(self.english)
                            .code_plain_text
                            .to_owned()
                    } else {
                        language.clone()
                    };
                    let copied = self.copied_code.is_some_and(|(i, t)| {
                        i == index && t.elapsed() < std::time::Duration::from_secs(2)
                    });
                    root = root.child(
                        div()
                            .absolute()
                            .left(row.origin.x - viewport.left() - px(16.))
                            .top(row.origin.y - viewport.top() - px(46.))
                            .w(row.width + px(32.))
                            .h(px(36.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.5))
                            .text_color(rgb(p.muted))
                            .child(
                                Button::new(("code-language", index))
                                    .ghost()
                                    .h(px(26.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .text_size(px(11.5))
                                    .text_color(rgb(p.muted))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .label(label)
                                    .tooltip(
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .code_set_language,
                                    )
                                    .on_click(cx.listener(move |_, ev: &ClickEvent, _, c| {
                                        c.emit(Changed::Code {
                                            node_pos: index,
                                            anchor: ev.position(),
                                        })
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(
                                        Button::new(("copy-code", index))
                                            .ghost()
                                            .h(px(26.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .text_size(px(11.5))
                                            .text_color(rgb(if copied {
                                                p.accent
                                            } else {
                                                p.muted
                                            }))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        icon(if copied { "check" } else { "copy" })
                                                            .with_size(px(13.)),
                                                    )
                                                    .child(if copied {
                                                        crate::desktop::editor_i18n::strings(
                                                            self.english,
                                                        )
                                                        .copied
                                                    } else {
                                                        crate::desktop::editor_i18n::strings(
                                                            self.english,
                                                        )
                                                        .copy
                                                    }),
                                            )
                                            .on_click(cx.listener(move |s, _, w, c| {
                                                if let Some(code) =
                                                    s.editor.projection().syntax.codes.get(index)
                                                {
                                                    c.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            s.editor.document.source()
                                                                [code.body.clone()]
                                                            .to_owned(),
                                                        ),
                                                    );
                                                    s.copied_code =
                                                        Some((index, std::time::Instant::now()));
                                                    c.notify();
                                                }
                                                s.focus(w, c);
                                            })),
                                    )
                                    .child(
                                        Button::new(("continue-code", index))
                                            .ghost()
                                            .h(px(26.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .text_size(px(11.5))
                                            .text_color(rgb(p.muted))
                                            .label(
                                                crate::desktop::editor_i18n::strings(self.english)
                                                    .code_continue_writing,
                                            )
                                            .on_click(cx.listener(move |s, _, w, c| {
                                                if !s.read_only {
                                                    s.editor.continue_code(index);
                                                    s.changed(w, c);
                                                }
                                                s.focus(w, c);
                                            })),
                                    ),
                            ),
                    );
                }
            }
            // Visual Table Grids (when caret is outside) & Floating Table Toolbar (when editing inside)
            if !self.editor.source_mode() {
                let active_table = self.editor.table_at(self.editor.document.selection().head);
                let mut idx = 0usize;
                while idx < self.layout.len() {
                    let Some(ti) = self.layout[idx].table_index else {
                        idx += 1;
                        continue;
                    };
                    let first_origin = self.layout[idx].origin;
                    let width = self.layout[idx].width;
                    let mut end = idx;
                    while end + 1 < self.layout.len()
                        && self.layout[end + 1].table_index == Some(ti)
                    {
                        end += 1;
                    }
                    let table_bottom = self.layout[end].origin.y + self.layout[end].height;
                    let visible =
                        table_bottom >= viewport.top() && first_origin.y < viewport.bottom();
                    if visible {
                        let left = first_origin.x - viewport.left();
                        let top = first_origin.y - viewport.top();
                        if active_table == Some(ti) {
                            // Floating Table Control Bar right above the active table
                            let bar_top = (top - px(38.)).max(px(6.));
                            let make_btn = |id: (&'static str, usize),
                                            label: &'static str,
                                            tip: &'static str,
                                            op: usize| {
                                Button::new(id)
                                    .ghost()
                                    .h(px(26.))
                                    .px(px(7.))
                                    .rounded(px(6.))
                                    .text_size(px(11.5))
                                    .text_color(rgb(p.ink))
                                    .tooltip(tip)
                                    .label(label)
                                    .on_click(cx.listener(move |s, _, w, c| {
                                        s.block(BLOCKS.len() + op, w, c);
                                    }))
                            };
                            root = root.child(
                                div()
                                    .id(("table-toolbar", ti))
                                    .occlude()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .absolute()
                                    .left(left)
                                    .top(bar_top)
                                    .h(px(32.))
                                    .px(px(6.))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .bg(rgb(p.paper))
                                    .border_1()
                                    .border_color(rgb(p.edge()))
                                    .rounded(px(9.))
                                    .shadow_sm()
                                    .child(make_btn(
                                        ("tbl-row-down", ti),
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_legacy_add_row,
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_row_below,
                                        0,
                                    ))
                                    .child(make_btn(
                                        ("tbl-row-del", ti),
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_legacy_del_row,
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_row_delete,
                                        2,
                                    ))
                                    .child(div().w(px(1.)).h(px(14.)).mx(px(3.)).bg(rgb(p.edge())))
                                    .child(make_btn(
                                        ("tbl-col-right", ti),
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_legacy_add_col,
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_col_right,
                                        3,
                                    ))
                                    .child(make_btn(
                                        ("tbl-col-del", ti),
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_legacy_del_col,
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_col_delete,
                                        5,
                                    ))
                                    .child(div().w(px(1.)).h(px(14.)).mx(px(3.)).bg(rgb(p.edge())))
                                    .child(make_btn(
                                        ("tbl-align-l", ti),
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_legacy_left,
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_align_left,
                                        6,
                                    ))
                                    .child(make_btn(
                                        ("tbl-align-c", ti),
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_legacy_center,
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_align_center,
                                        7,
                                    ))
                                    .child(make_btn(
                                        ("tbl-align-r", ti),
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_legacy_right,
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .table_align_right,
                                        8,
                                    ))
                                    .child(
                                        div()
                                            .pl(px(8.))
                                            .text_size(px(11.))
                                            .text_color(rgb(p.muted))
                                            .child(
                                                crate::desktop::editor_i18n::strings(self.english)
                                                    .table_legacy_tab_hint,
                                            ),
                                    ),
                            );
                        } else if let Some(table) =
                            self.editor.projection().syntax.tables.get(ti).cloned()
                        {
                            let source = self.editor.document.source();
                            let head_cells = crate::mv_core::markdown::table_cells(
                                source.get(table.head.clone()).unwrap_or_default(),
                            );
                            let cols = table.alignments.len().max(head_cells.len()).max(1);
                            let mut grid = div()
                                .id(("visual-table", ti))
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .absolute()
                                .left(left)
                                .top(top)
                                .w(width)
                                .bg(rgb(p.paper))
                                .border_1()
                                .border_color(rgb(p.edge()))
                                .rounded(px(10.))
                                .overflow_hidden()
                                .flex()
                                .flex_col();
                            // Header row
                            let mut header_row = div()
                                .h(px(40.))
                                .w_full()
                                .bg(rgb(p.rail()))
                                .border_b_1()
                                .border_color(rgb(p.edge()))
                                .flex()
                                .items_center();
                            for col in 0..cols {
                                let text = head_cells
                                    .get(col)
                                    .map(|(_, s)| s.clone())
                                    .unwrap_or_default();
                                let align = table.alignments.get(col).copied().unwrap_or_default();
                                header_row = header_row.child(
                                    div()
                                        .id(("tcell-h", ti * 1024 + col))
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .px(px(12.))
                                        .when(col > 0, |d| {
                                            d.border_l_1().border_color(rgb(p.edge()))
                                        })
                                        .flex()
                                        .items_center()
                                        .when(
                                            matches!(
                                                align,
                                                crate::mv_core::markdown::Align::Center
                                            ),
                                            |d| d.justify_center(),
                                        )
                                        .when(
                                            matches!(align, crate::mv_core::markdown::Align::Right),
                                            |d| d.justify_end(),
                                        )
                                        .cursor_text()
                                        .text_size(px((self.prose_size * 0.88).clamp(13., 17.)))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(p.ink))
                                        .child(div().min_w_0().text_ellipsis().child(text))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |s, _, w, c| {
                                                s.editor.table_select_cell(ti, None, col);
                                                s.changed(w, c);
                                                s.focus(w, c);
                                            }),
                                        ),
                                );
                            }
                            grid = grid.child(header_row);
                            // Body rows
                            for (r_idx, row_range) in table.rows.iter().enumerate() {
                                let cells = crate::mv_core::markdown::table_cells(
                                    source.get(row_range.clone()).unwrap_or_default(),
                                );
                                let mut body_row = div()
                                    .h(px(38.))
                                    .w_full()
                                    .when(r_idx > 0, |d| d.border_t_1().border_color(rgb(p.edge())))
                                    .flex()
                                    .items_center();
                                for col in 0..cols {
                                    let text =
                                        cells.get(col).map(|(_, s)| s.clone()).unwrap_or_default();
                                    let align =
                                        table.alignments.get(col).copied().unwrap_or_default();
                                    body_row = body_row.child(
                                        div()
                                            .id(("tcell-b", ti * 65536 + r_idx * 128 + col))
                                            .flex_1()
                                            .min_w_0()
                                            .h_full()
                                            .px(px(12.))
                                            .when(col > 0, |d| {
                                                d.border_l_1().border_color(rgb(p.edge()))
                                            })
                                            .flex()
                                            .items_center()
                                            .when(
                                                matches!(
                                                    align,
                                                    crate::mv_core::markdown::Align::Center
                                                ),
                                                |d| d.justify_center(),
                                            )
                                            .when(
                                                matches!(
                                                    align,
                                                    crate::mv_core::markdown::Align::Right
                                                ),
                                                |d| d.justify_end(),
                                            )
                                            .cursor_text()
                                            .text_size(px((self.prose_size * 0.88).clamp(13., 17.)))
                                            .text_color(rgb(p.ink))
                                            .child(div().min_w_0().text_ellipsis().child(text))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |s, _, w, c| {
                                                    s.editor.table_select_cell(
                                                        ti,
                                                        Some(r_idx),
                                                        col,
                                                    );
                                                    s.changed(w, c);
                                                    s.focus(w, c);
                                                }),
                                            ),
                                    );
                                }
                                grid = grid.child(body_row);
                            }
                            root = root.child(grid);
                        }
                    }
                    idx = end + 1;
                }

                // Inline Local Image Previews (when caret is away from image line)
                let sel_head = self.editor.selection().head;
                for row in self.layout.iter().filter(|r| {
                    r.origin.y + r.height >= viewport.top() && r.origin.y < viewport.bottom()
                }) {
                    let Some(img_i) = row.image_index else {
                        continue;
                    };
                    if sel_head >= row.range.start && sel_head <= row.range.end {
                        continue;
                    }
                    let Some(image) = self.editor.projection().syntax.images.get(img_i).cloned()
                    else {
                        continue;
                    };
                    let left = row.origin.x - viewport.left();
                    let top = row.origin.y - viewport.top();
                    let is_remote = image.url.contains("://")
                        || image.url.starts_with("data:")
                        || image.url.starts_with("//");
                    let resolved_local = if is_remote {
                        None
                    } else {
                        let path = std::path::Path::new(&image.url);
                        let candidate = if path.is_absolute() {
                            Some(path.to_path_buf())
                        } else {
                            self.base_dir.as_ref().map(|b| b.join(path))
                        };
                        candidate.filter(|p| p.is_file())
                    };
                    let caption = if image.alt.is_empty() {
                        image.url.clone()
                    } else {
                        image.alt.clone()
                    };
                    let full_start = image.full.start;
                    let full_end = image.full.end;
                    let card = div()
                        .id(("inline-image", img_i))
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, w, c| {
                                c.stop_propagation();
                                s.select_source(full_start..full_end, w, c);
                                s.focus(w, c);
                            }),
                        )
                        .absolute()
                        .left(left)
                        .top(top + px(6.))
                        .w(row.width)
                        .h(px(208.))
                        .bg(rgb(p.rail()))
                        .border_1()
                        .border_color(rgb(p.edge()))
                        .rounded(px(10.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.));
                    let card = if let Some(path) = resolved_local {
                        card.child(
                            img(ImageSource::from(path))
                                .max_h(px(174.))
                                .max_w_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .when(!image.alt.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(p.muted))
                                    .child(image.alt.clone()),
                            )
                        })
                    } else {
                        card.child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(p.ink))
                                .child(caption),
                        )
                        .child(
                            div().text_size(px(11.5)).text_color(rgb(p.muted)).child(
                                if is_remote {
                                    crate::desktop::editor_i18n::strings(self.english)
                                        .img_legacy_remote_disabled
                                } else {
                                    crate::desktop::editor_i18n::strings(self.english)
                                        .img_legacy_local_not_found
                                },
                            ),
                        )
                    };
                    root = root.child(card);
                }
            }
            // Contextual Selection Bubble Menu — high-contrast editorial floating capsule
            let selection = self.editor.selection();
            if !self.read_only
                && !self.editor.source_mode()
                && !selection.range().is_empty()
                && !self.dragging
                && self.slash.is_none()
                && self.editor.marked_range().is_none()
            {
                let rects = selection_rects(&self.layout, selection.range());
                if let Some(first) = rects.first() {
                    let bubble_w = px(296.);
                    let bubble_h = px(38.);
                    let center_x = first.left() + first.size.width / 2. - viewport.left();
                    let left = (center_x - bubble_w / 2.)
                        .max(px(12.))
                        .min((viewport.size.width - bubble_w - px(12.)).max(px(12.)));
                    let above = first.top() - viewport.top() - bubble_h - px(10.);
                    let top = if above >= px(8.) {
                        above
                    } else {
                        (first.bottom() - viewport.top() + px(10.))
                            .min((viewport.size.height - bubble_h - px(8.)).max(px(8.)))
                    };
                    let bp = p.floating();
                    root = root.child(
                        div()
                            .id("bubble-menu")
                            .role(Role::Toolbar)
                            .aria_label(
                                crate::desktop::editor_i18n::strings(self.english).bubble_aria,
                            )
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .absolute()
                            .left(left)
                            .top(top)
                            .h(bubble_h)
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .bg(rgb(bp.paper))
                            .border_1()
                            .border_color(rgb(bp.edge()))
                            .rounded(px(10.))
                            .shadow_lg()
                            .child(
                                IconButton::new(
                                    "bubble-bold",
                                    "bold",
                                    crate::desktop::platform::labeled_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english).fmt_bold,
                                        "B",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|s, _, w, c| s.format("**", w, c))),
                            )
                            .child(
                                IconButton::new(
                                    "bubble-italic",
                                    "italic",
                                    crate::desktop::platform::labeled_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .fmt_italic,
                                        "I",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|s, _, w, c| s.format("*", w, c))),
                            )
                            .child(
                                IconButton::new(
                                    "bubble-strike",
                                    "strikethrough",
                                    crate::desktop::platform::labeled_shift_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .fmt_strike,
                                        "X",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|s, _, w, c| s.format("~~", w, c))),
                            )
                            .child(
                                IconButton::new(
                                    "bubble-code",
                                    "code",
                                    crate::desktop::platform::labeled_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .fmt_inline_code,
                                        "E",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|s, _, w, c| s.format("`", w, c))),
                            )
                            .child(div().w(px(1.)).h(px(16.)).mx(px(3.)).bg(rgb(bp.edge())))
                            .child(
                                IconButton::new(
                                    "bubble-h1",
                                    "h1",
                                    crate::desktop::platform::labeled_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english).fmt_h1,
                                        "1",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|s, _, w, c| s.block(1, w, c))),
                            )
                            .child(
                                IconButton::new(
                                    "bubble-h2",
                                    "h2",
                                    crate::desktop::platform::labeled_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english).fmt_h2,
                                        "2",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|s, _, w, c| s.block(2, w, c))),
                            )
                            .child(
                                IconButton::new(
                                    "bubble-h3",
                                    "h3",
                                    crate::desktop::platform::labeled_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english).fmt_h3,
                                        "3",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|s, _, w, c| s.block(3, w, c))),
                            )
                            .child(div().w(px(1.)).h(px(16.)).mx(px(3.)).bg(rgb(bp.edge())))
                            .child(
                                IconButton::new(
                                    "bubble-link",
                                    "link",
                                    crate::desktop::platform::labeled_shortcut(
                                        crate::desktop::editor_i18n::strings(self.english)
                                            .fmt_edit_link,
                                        "K",
                                    ),
                                    bp,
                                )
                                .compact()
                                .on_click(cx.listener(|_, _, _, c| c.emit(Changed::Link))),
                            ),
                    );
                }
            }
        }
        let slash_open = self.slash.is_some();
        let slash_presence = Presence::new("writer-slash", slash_open)
            .transition(Transition::new(Duration::from_millis(if slash_open {
                120
            } else {
                75
            })))
            .sample(window, cx);
        if slash_presence.should_render() {
            let selected = self.slash.unwrap_or(0);
            let caret = if is_prose {
                let head = self.prose.selection().head();
                let layout = self.prose_layout.borrow();
                layout
                    .caret_bounds(head)
                    .or_else(|| layout.caret_bounds(head.saturating_sub(1)))
                    .unwrap_or(viewport)
            } else {
                self.caret(self.editor.selection().head)
                    .unwrap_or(self.bounds)
            };
            let viewport = self.scroll.bounds();
            let choices = self.choices();
            let row_h = 32.;
            let group_h = 24.;
            // Measure exact cumulative heights so we NEVER clip a row in half at the bottom edge.
            let mut item_heights: Vec<f32> = Vec::new();
            let mut prev_group = "";
            if choices.is_empty() {
                item_heights.push(row_h);
            } else {
                for &idx in &choices {
                    let g = BLOCKS[idx].group;
                    if g != prev_group {
                        item_heights.push(group_h);
                        prev_group = g;
                    }
                    item_heights.push(row_h);
                }
            }
            let content_height: f32 = item_heights.iter().sum();
            let pad_v = 10.;
            let max_list_h = 392.0_f32;
            let above = (caret.top() - viewport.top() - px(8.)).max(px(0.));
            let below_start = caret.bottom() - viewport.top() + px(6.);
            let below_space = (viewport.size.height - below_start - px(8.)).max(px(0.));
            let desired_h = content_height.min(max_list_h) + pad_v;
            let flip = below_space < px(desired_h) && above > below_space;
            let available = if flip { above } else { below_space };
            let budget = (f32::from(available) - pad_v).min(max_list_h).max(row_h);
            let final_list_h = if content_height <= budget {
                content_height
            } else {
                let mut acc = 0.0_f32;
                for h in &item_heights {
                    if acc + *h > budget {
                        break;
                    }
                    acc += *h;
                }
                acc.max(row_h)
            };
            let height = final_list_h + pad_v;
            let menu_w = px(240.);
            let preview_w = px(192.);
            let preview_gap = px(6.);
            let left = (caret.left() - viewport.left())
                .max(px(12.))
                .min((viewport.size.width - menu_w - px(12.)).max(px(12.)));
            let base_top = if flip {
                caret.top() - viewport.top() - px(height + 6.)
            } else {
                below_start
            };
            let shift = if cx.reduce_motion() {
                0.
            } else {
                let d = (1. - slash_presence.progress) * 4.;
                if flip { d } else { -d }
            };
            let top = (base_top + px(shift)).max(px(8.));
            let sp = crate::desktop::prose_view::floating_palette(p);
            let active_choice = choices.get(selected).or_else(|| choices.first()).copied();
            let mut menu = div()
                .id("slash-menu")
                .when(slash_open, |d| {
                    d.occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                })
                .absolute()
                .left(left)
                .top(top)
                .opacity(slash_presence.progress)
                .w(menu_w)
                .p(px(6.))
                .bg(rgb(sp.paper))
                .border_1()
                .border_color(p.floating_border())
                .rounded(px(RADIUS_XL))
                .shadow_lg();
            let mut items = div()
                .id("slash-choices")
                .h(px(final_list_h))
                .overflow_y_scroll()
                .track_scroll(&self.slash_scroll);
            if choices.is_empty() {
                items = items.child(
                    div()
                        .h(px(row_h))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .text_size(px(12.5))
                        .text_color(rgb(sp.muted))
                        .child(crate::desktop::editor_i18n::strings(self.english).slash_no_match),
                );
            }
            let mut last_group = "";
            let mut first_in_scroll = true;
            for (position, index) in choices.iter().copied().enumerate() {
                let b = &BLOCKS[index];
                if b.group != last_group {
                    last_group = b.group;
                    items = items.child(
                        div()
                            .h(px(group_h))
                            .px(px(8.))
                            .pt(px(if first_in_scroll { 2. } else { 5. }))
                            .flex()
                            .items_center()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Hsla {
                                a: 0.82,
                                ..rgb(sp.muted).into()
                            })
                            .child(localized_block_group(index)),
                    );
                }
                first_in_scroll = false;
                let is_selected = position == selected;
                items = items.child(
                    div()
                        .id(("slash-row", index))
                        .on_hover(cx.listener(move |s, hovered: &bool, _, c| {
                            if *hovered && s.slash.is_some() && s.slash != Some(position) {
                                s.slash = Some(position);
                                c.notify();
                            }
                        }))
                        .child(
                            Button::new(("slash", index))
                                .ghost()
                                .h(px(row_h))
                                .w_full()
                                .px(px(8.))
                                .rounded(px(6.))
                                .justify_start()
                                .when(is_selected, |btn| btn.bg(rgb(sp.hover)))
                                .accessibility_label(localized_block_title(index))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(9.))
                                        .child(
                                            div()
                                                .size(px(16.))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(rgb(if is_selected {
                                                    sp.accent
                                                } else {
                                                    sp.muted
                                                }))
                                                .child(icon(b.icon).with_size(px(15.))),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(13.))
                                                .font_weight(FontWeight::NORMAL)
                                                .text_color(rgb(sp.ink))
                                                .text_ellipsis()
                                                .child(localized_block_title(index)),
                                        )
                                        .when(!b.hint.is_empty(), |d| {
                                            d.child(
                                                crate::desktop::ui::UiKbd::new(b.hint, sp)
                                                    .compact()
                                                    .active(is_selected),
                                            )
                                        }),
                                )
                                .on_click(cx.listener(move |s, _, w, c| {
                                    if s.slash.is_some() {
                                        s.block(index, w, c);
                                    }
                                })),
                        ),
                );
            }
            menu = menu.child(items);
            root = root.child(menu);
            // Side Live Visual Preview Card (shown beside slash menu when window has room!)
            if let Some(preview_idx) = active_choice {
                let b = &BLOCKS[preview_idx];
                let right_slot = left + menu_w + preview_gap;
                let preview_left = if right_slot + preview_w + px(12.) <= viewport.size.width {
                    Some(right_slot)
                } else if left >= preview_w + preview_gap + px(12.) {
                    Some(left - preview_w - preview_gap)
                } else {
                    None
                };
                if let Some(pl) = preview_left {
                    root = root.child(crate::desktop::prose_view::render_slash_preview_card(
                        preview_idx,
                        b,
                        pl,
                        top,
                        slash_presence.progress,
                        p,
                        cx.theme().mono_font_family.clone(),
                    ));
                }
            }
        }
        if let Some(selected_wiki) = self.wiki_suggest
            && !self.read_only
        {
            let wiki_choices = self.wiki_choices();
            if !wiki_choices.is_empty() {
                let caret = if is_prose {
                    let head = self.prose.selection().head();
                    let layout = self.prose_layout.borrow();
                    layout
                        .caret_bounds(head)
                        .or_else(|| layout.caret_bounds(head.saturating_sub(1)))
                        .unwrap_or(viewport)
                } else {
                    self.caret(self.editor.selection().head)
                        .unwrap_or(self.bounds)
                };
                let menu_w = px(280.);
                let row_h = 32.0_f32;
                let pad_v = 10.0_f32;
                let list_h = (wiki_choices.len() as f32 * row_h).min(228.0);
                let total_h = list_h + pad_v;
                let below_start = caret.bottom() - viewport.top() + px(6.);
                let below_space = (viewport.size.height - below_start - px(8.)).max(px(0.));
                let above = (caret.top() - viewport.top() - px(8.)).max(px(0.));
                let flip = below_space < px(total_h) && above > below_space;
                let left = (caret.left() - viewport.left())
                    .max(px(12.))
                    .min((viewport.size.width - menu_w - px(12.)).max(px(12.)));
                let top = if flip {
                    (caret.top() - viewport.top() - px(total_h + 6.)).max(px(8.))
                } else {
                    below_start.max(px(8.))
                };
                let sp = crate::desktop::prose_view::floating_palette(p);
                let active_wiki = selected_wiki.min(wiki_choices.len() - 1);
                let mut wiki_list = div()
                    .id("wiki-suggest-choices")
                    .max_h(px(228.))
                    .overflow_y_scroll();
                for (pos, &target_idx) in wiki_choices.iter().enumerate() {
                    let Some((target, rel_hint)) = self.wiki_targets.get(target_idx) else {
                        continue;
                    };
                    let is_selected = pos == active_wiki;
                    wiki_list = wiki_list.child(
                        div()
                            .id(("wiki-choice", target_idx))
                            .h(px(row_h))
                            .px(px(8.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(if is_selected {
                                sp.selection_bg()
                            } else {
                                rgb(sp.paper).into()
                            })
                            .hover(|h| h.bg(rgb(sp.hover)))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |s, _, w, c| {
                                s.accept_wiki_choice(target_idx, w, c);
                            }))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(if is_selected {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(sp.ink))
                                    .child(target.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(sp.muted))
                                    .child(rel_hint.clone()),
                            ),
                    );
                }
                root = root.child(
                    div()
                        .id("wiki-suggest-menu")
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .absolute()
                        .left(left)
                        .top(top)
                        .w(menu_w)
                        .p(px(6.))
                        .bg(rgb(sp.paper))
                        .border_1()
                        .border_color(p.floating_border())
                        .rounded(px(RADIUS_XL))
                        .shadow_lg()
                        .child(wiki_list),
                );
            }
        }
        if self.table_picker && !self.read_only {
            let caret = if is_prose {
                let head = self.prose.selection().head();
                let layout = self.prose_layout.borrow();
                layout
                    .caret_bounds(head)
                    .or_else(|| layout.caret_bounds(head.saturating_sub(1)))
                    .unwrap_or(viewport)
            } else {
                self.caret(self.editor.selection().head)
                    .unwrap_or(self.bounds)
            };
            let picker_w = px(214.);
            let picker_h = 192.0_f32;
            let below_start = caret.bottom() - viewport.top() + px(6.);
            let below_space = (viewport.size.height - below_start - px(8.)).max(px(0.));
            let above = (caret.top() - viewport.top() - px(8.)).max(px(0.));
            let flip = below_space < px(picker_h) && above > below_space;
            let picker_left = (caret.left() - viewport.left())
                .max(px(12.))
                .min((viewport.size.width - picker_w - px(12.)).max(px(12.)));
            let picker_top = if flip {
                (caret.top() - viewport.top() - px(picker_h + 6.)).max(px(8.))
            } else {
                below_start.max(px(8.))
            };
            root = root.child(crate::desktop::prose_view::render_slash_table_picker(
                self.slash_table_dims,
                picker_left,
                picker_top,
                1.0,
                p,
                cx,
            ));
        }
        root = root.vertical_scrollbar(&self.scroll);
        root.into_any_element()
    }
}
