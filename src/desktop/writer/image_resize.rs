//! A drag is a visual preview. Only releasing a handle changes the document.

use super::{CardTarget, Writer};
use crate::desktop::theme::Palette;
use crate::{image_size::MAX_IMAGE_WIDTH, prose_engine::ProseEngine};
use gpui_kit::{
    Bounds, Context, DispatchPhase, MouseMoveEvent, Pixels, Point, canvas, div, prelude::*, px, rgb,
};

#[derive(Clone, Copy)]
pub(in crate::desktop) struct ImageCorner {
    pub left: bool,
    pub top: bool,
}

#[derive(Clone, Copy)]
pub(in crate::desktop) struct ImageResize {
    card: CardTarget,
    pub node_pos: usize,
    corner: ImageCorner,
    origin: Point<Pixels>,
    pointer: Point<Pixels>,
    initial: (f32, f32),
    ratio: f32,
    max_width: f32,
    pub width: Option<u32>,
}

impl ImageResize {
    pub fn new(
        card: CardTarget,
        node_pos: usize,
        corner: ImageCorner,
        origin: Point<Pixels>,
        initial: (f32, f32),
        natural: (u32, u32),
        max_width: f32,
    ) -> Self {
        let ratio = natural.1 as f32 / natural.0 as f32;
        Self {
            card,
            node_pos,
            corner,
            origin,
            pointer: origin,
            initial,
            ratio,
            max_width: max_width.min(MAX_IMAGE_WIDTH as f32 / ratio),
            width: None,
        }
    }

    pub fn valid_for(&self, writer: &Writer) -> bool {
        writer.is_prose_mode()
            && !writer.input_blocked
            && writer.selected_card == Some(self.card)
            && self.card.resolve(&writer.prose).is_some()
    }

    pub(super) fn update(&mut self, point: Point<Pixels>) {
        self.pointer = point;
        let dx = f32::from(point.x - self.origin.x) * if self.corner.left { -1. } else { 1. };
        let dy = f32::from(point.y - self.origin.y) * if self.corner.top { -1. } else { 1. };
        let (w, h) = self.initial;
        // A horizontal pull controls width even on a portrait, and a vertical
        // pull controls height even on a panorama. Blend the two continuously
        // as the pointer changes direction, always from the original bounds.
        let distance_sq = dx * dx + dy * dy;
        if distance_sq <= 4. {
            self.width = None;
            return;
        }
        let vertical_weight = dy * dy / distance_sq;
        let delta = dx + (dy * w / h - dx) * vertical_weight;
        let max = self.max_width.min(MAX_IMAGE_WIDTH as f32).floor().max(1.);
        let width = (w + delta).clamp(32.0_f32.min(w).min(max), max).round();
        self.width = (width != w).then_some(width as u32);
    }

    /// Compensate for the paragraph's alignment while dragging so the
    /// opposite corner stays fixed. The paragraph alignment itself is saved.
    pub fn preview_offset(self, size: (f32, f32), align: &str) -> (f32, f32) {
        let alignment = match align {
            "center" => 0.5,
            "right" => 1.,
            _ => 0.,
        };
        let x = (size.0 - self.initial.0) * (alignment - if self.corner.left { 1. } else { 0. });
        let y = if self.corner.top {
            self.initial.1 - size.1
        } else {
            0.
        };
        (x, y)
    }

    fn preview_size(self) -> (f32, f32) {
        self.width.map_or(self.initial, |width| {
            let w = width as f32;
            (w, (w * self.ratio).round().max(1.))
        })
    }

    /// Shrinking the last image would otherwise clamp the scroll offset on
    /// every frame, moving the entire page under the pointer. A top handle
    /// already preserves the bottom edge through its frame margin.
    pub(super) fn scroll_reserve(self) -> f32 {
        if self.corner.top {
            return 0.;
        }
        (self.initial.1 - self.preview_size().1).max(0.)
    }

    /// Put the dimensions beside the pointer even when the top of a tall
    /// image has scrolled out of view. Keep a resize cursor across the canvas.
    pub(super) fn feedback(
        self,
        viewport: Bounds<Pixels>,
        palette: Palette,
        cx: &Context<Writer>,
    ) -> impl IntoElement {
        let p = palette.floating();
        let (w, h) = self.preview_size();
        let x = (self.pointer.x - viewport.left() + px(14.))
            .min(viewport.size.width - px(142.))
            .max(px(4.));
        let y = (self.pointer.y - viewport.top() + px(16.))
            .min(viewport.size.height - px(35.))
            .max(px(4.));
        let diagonal = self.corner.left == self.corner.top;
        // The feedback layer occludes the editor. Listen during capture so the
        // drag also continues over other hitboxes and outside the text column.
        let on_move = cx.listener(|writer, event: &MouseMoveEvent, window, cx| {
            if writer.image_resize.is_some() {
                cx.stop_propagation();
                writer.mouse_move(event, window, cx);
            }
        });
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                on_move(event, window, cx);
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .when(diagonal, |d| d.cursor_nwse_resize())
            .when(!diagonal, |d| d.cursor_nesw_resize())
            .child(
                div()
                    .absolute()
                    .left(x)
                    .top(y)
                    .bg(rgb(p.paper))
                    .rounded(px(6.))
                    .shadow_sm()
                    .px(px(9.))
                    .py(px(4.))
                    .text_color(rgb(p.ink))
                    .text_size(px(12.))
                    .child(format!("{w:.0} × {h:.0} px")),
            )
    }

    pub(super) fn commit(self, prose: &mut ProseEngine) -> Option<usize> {
        let key = self.card.resolve(prose)?;
        let width = self.width?;
        prose
            .set_image_width(self.node_pos, Some(width))
            .then_some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px};

    fn resize(prose: &ProseEngine, left: bool, top: bool) -> ImageResize {
        ImageResize::new(
            CardTarget::new(prose, 0),
            1,
            ImageCorner { left, top },
            point(px(0.), px(0.)),
            (400., 300.),
            (800, 600),
            740.,
        )
    }

    #[test]
    fn four_corners_scale_from_the_initial_frame_and_respect_the_column() {
        let prose = ProseEngine::from_markdown("![](a.jpg)");
        for (left, x) in [(true, -1.), (false, 1.)] {
            for (top, y) in [(true, -1.), (false, 1.)] {
                let mut drag = resize(&prose, left, top);
                for (delta, width) in [
                    (1., None),
                    (80., Some(480)),
                    (800., Some(740)),
                    (-80., Some(320)),
                    (-800., Some(32)),
                    (0., None),
                ] {
                    drag.update(point(px(x * delta), px(y * delta * 0.75)));
                    assert_eq!(drag.width, width);
                }
            }
        }
    }

    #[test]
    fn single_axis_pulls_follow_the_pointer_on_tall_and_wide_images() {
        let prose = ProseEngine::from_markdown("![](a.jpg)");
        for (initial, dx, dy, expected) in [
            ((200., 800.), 100., 0., 300),
            ((400., 100.), 0., 25., 500),
            ((200., 800.), -40., 0., 160),
            ((400., 100.), 0., -10., 360),
        ] {
            let mut drag = ImageResize::new(
                CardTarget::new(&prose, 0),
                1,
                ImageCorner {
                    left: false,
                    top: false,
                },
                point(px(100.), px(140.)),
                initial,
                (initial.0 as u32, initial.1 as u32),
                740.,
            );
            drag.update(point(px(100. + dx), px(140. + dy)));
            assert_eq!(drag.width, Some(expected));
            drag.update(point(px(101.), px(139.)));
            assert_eq!(drag.width, None);
        }
    }

    #[test]
    fn preview_anchors_the_opposite_corner_for_every_alignment() {
        let prose = ProseEngine::from_markdown("![](a.jpg)");
        for left in [true, false] {
            for top in [true, false] {
                let drag = resize(&prose, left, top);
                for (align, factor) in [("left", 0.), ("center", 0.5), ("right", 1.)] {
                    for (w, h) in [(480., 360.), (400., 300.), (320., 240.)] {
                        let (x, y) = drag.preview_offset((w, h), align);
                        let aligned_x = (740. - w) * factor + x;
                        let fixed_x = aligned_x + if left { w } else { 0. };
                        let fixed_y = y + if top { h } else { 0. };
                        assert_eq!(fixed_x, 340. * factor + if left { 400. } else { 0. });
                        assert_eq!(fixed_y, if top { 300. } else { 0. });
                    }
                }
            }
        }
    }

    #[test]
    fn a_smaller_preview_does_not_reduce_the_scrollable_height() {
        let prose = ProseEngine::from_markdown("![](a.jpg)");
        for top in [false, true] {
            let mut drag = resize(&prose, false, top);
            for dx in [-160., -80., 0., 80.] {
                drag.update(point(px(dx), px(0.)));
                let size = drag.preview_size();
                let (_, margin) = drag.preview_offset(size, "left");
                assert_eq!(
                    size.1 + margin + drag.scroll_reserve(),
                    (size.1 + margin).max(300.)
                );
            }
        }
    }

    #[test]
    fn returning_to_the_start_does_not_write_a_width_or_create_undo_history() {
        let mut prose = ProseEngine::from_markdown("![photo](a.jpg)");
        let mut drag = resize(&prose, true, true);
        drag.update(point(px(-40.), px(-30.)));
        assert_eq!(drag.width, Some(440));
        drag.update(point(px(0.), px(0.)));
        assert_eq!(drag.commit(&mut prose), None);
        assert!(!prose.undo());
    }

    #[test]
    fn resize_commits_once_and_rejects_a_stale_target() {
        let source = "![图](https://example.org/image.png)\n";
        let mut prose = ProseEngine::from_markdown(source);
        let mut drag = resize(&prose, false, false);
        assert_eq!(drag.commit(&mut prose), None);
        for step in 1..=60 {
            drag.update(point(px(4. * step as f32), px(3. * step as f32)));
        }
        assert_eq!(prose.markdown(), source);
        assert_eq!(drag.commit(&mut prose), Some(0));
        assert!(prose.markdown().contains("width=\"640\""));
        assert!(prose.undo());
        assert_eq!(prose.markdown(), source);
        assert_eq!(drag.commit(&mut prose), None);
        assert!(prose.redo());
        assert!(prose.markdown().contains("width=\"640\""));
    }
}
