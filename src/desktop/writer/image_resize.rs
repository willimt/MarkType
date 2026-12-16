//! A drag is a visual preview. Only releasing a handle changes the document.

use super::{CardTarget, Writer};
use crate::desktop::theme::Palette;
use crate::{image_size::MAX_IMAGE_WIDTH, prose_engine::ProseEngine};
use gpui_kit::{Bounds, Pixels, Point, div, prelude::*, px, rgb};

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
        // Project movement onto the corner's diagonal. The scale depends on
        // the original frame, so rounding the preview never accumulates drift.
        let scale = 1. + (dx * w + dy * h) / (w * w + h * h);
        let max = self.max_width.min(MAX_IMAGE_WIDTH as f32).floor().max(1.);
        let width = (w * scale).clamp(32.0_f32.min(w).min(max), max).round();
        self.width = (dx.hypot(dy) > 2. && width != w).then_some(width as u32);
    }

    /// Put the dimensions beside the pointer even when the top of a tall
    /// image has scrolled out of view. Keep a resize cursor across the canvas.
    pub(super) fn feedback(self, viewport: Bounds<Pixels>, palette: Palette) -> impl IntoElement {
        let p = palette.floating();
        let (w, h) = self.width.map_or(self.initial, |w| {
            (w as f32, (w as f32 * self.ratio).round().max(1.))
        });
        let x = (self.pointer.x - viewport.left() + px(14.))
            .min(viewport.size.width - px(142.))
            .max(px(4.));
        let y = (self.pointer.y - viewport.top() + px(16.))
            .min(viewport.size.height - px(35.))
            .max(px(4.));
        let diagonal = self.corner.left == self.corner.top;
        div()
            .absolute()
            .inset_0()
            .occlude()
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
