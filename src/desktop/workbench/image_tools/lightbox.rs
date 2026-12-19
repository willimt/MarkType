//! Full-size, pointer-centred image navigation. Never fetch a remote image
//! merely because it is next to the currently visible image.

use super::*;
use gpui_kit::{MouseMoveEvent, MouseUpEvent, ObjectFit, point};

struct Slide {
    url: String,
    caption: String,
    path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Zoom {
    scale: f32,
    offset: (f32, f32),
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: 1.,
            offset: (0., 0.),
        }
    }
}

impl Zoom {
    fn around(&mut self, factor: f32, (x, y): (f32, f32)) {
        // The native-pixel preset can exceed 12× for a very tall document.
        let next = (self.scale * factor).clamp(0.2, self.scale.max(12.));
        let ratio = next / self.scale;
        self.offset = (
            x - (x - self.offset.0) * ratio,
            y - (y - self.offset.1) * ratio,
        );
        self.scale = next;
    }

    fn native(viewport: (f32, f32), natural: (u32, u32), dpi: f32) -> Self {
        let fit = Self::base_scale(viewport, natural);
        Self {
            scale: (1. / (dpi * fit)).clamp(0.2, 256.),
            ..Default::default()
        }
    }

    fn base_scale((vw, vh): (f32, f32), natural: (u32, u32)) -> f32 {
        (vw / natural.0.max(1) as f32)
            .min(vh / natural.1.max(1) as f32)
            .min(1.)
    }

    fn fit(&mut self, viewport: (f32, f32), natural: (u32, u32)) -> (f32, f32, f32, f32) {
        let (vw, vh) = viewport;
        let (w, h) = (natural.0.max(1) as f32, natural.1.max(1) as f32);
        let scale = Self::base_scale(viewport, natural) * self.scale;
        let (w, h) = (w * scale, h * scale);
        let xmax = ((w - vw) * 0.5).max(0.);
        let ymax = ((h - vh) * 0.5).max(0.);
        self.offset.0 = self.offset.0.clamp(-xmax, xmax);
        self.offset.1 = self.offset.1.clamp(-ymax, ymax);
        (
            (vw - w) / 2. + self.offset.0,
            (vh - h) / 2. + self.offset.1,
            w,
            h,
        )
    }
}

pub(super) struct Viewer {
    slides: Vec<Slide>,
    at: usize,
    zoom: Zoom,
    drag: Option<Point<Pixels>>,
    center: Rc<Cell<Point<Pixels>>>,
    natural: Option<(u32, u32)>,
}

impl Viewer {
    fn open(wb: &Workbench, path: &Path, caption: &str, url: &str, cx: &App) -> Self {
        let mut slides = Vec::new();
        let mut selected = None;
        if let Some(target) = Target::current(wb, cx)
            && let Some(pictures) = refs::collect(&target.source)
        {
            let mut paths = std::collections::HashMap::new();
            for picture in pictures {
                let local = if picture.url == url {
                    if selected.is_none() || picture.caption == caption {
                        selected = Some(slides.len());
                    }
                    path.to_owned()
                } else if let Some(local) = paths
                    .entry(picture.url.clone())
                    .or_insert_with(|| target.preview(&picture.url, &wb.image_cache))
                    .clone()
                {
                    local
                } else {
                    continue;
                };
                slides.push(Slide {
                    url: picture.url,
                    caption: picture.caption,
                    path: local,
                });
            }
        }
        let at = selected.unwrap_or_else(|| {
            slides.insert(
                0,
                Slide {
                    url: url.to_owned(),
                    caption: caption.to_owned(),
                    path: path.to_owned(),
                },
            );
            0
        });
        slides[at].caption = caption.to_owned();
        Self {
            slides,
            at,
            zoom: Zoom::default(),
            drag: None,
            center: Rc::new(Cell::new(point(px(0.), px(0.)))),
            natural: None,
        }
    }

    fn key(&mut self, key: &str) -> bool {
        match key {
            "left" | "right" => {
                let count = self.slides.len();
                if count <= 1 {
                    return false;
                }
                self.at = if key == "left" {
                    (self.at + count - 1) % count
                } else {
                    (self.at + 1) % count
                };
                self.natural = None;
                self.zoom = Zoom::default();
            }
            "+" | "=" | "add" => self.zoom.around(1.25, (0., 0.)),
            "-" | "subtract" => self.zoom.around(0.8, (0., 0.)),
            "0" => self.zoom = Zoom::default(),
            _ => return false,
        }
        self.drag = None;
        true
    }
}

impl ImageTools {
    pub(in crate::desktop::workbench) fn reset_lightbox(&mut self) {
        self.viewer = None;
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn image_lightbox_key(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.image_tools.viewer.as_mut().is_some_and(|v| v.key(key)) {
            cx.notify();
            true
        } else {
            false
        }
    }

    fn close_image_lightbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.image_tools.reset_lightbox();
        self.overlay = OverlayKind::None;
        self.focus_tab(self.active_tab, window, cx);
        cx.notify();
    }

    pub(in crate::desktop::workbench) fn render_image_lightbox(
        &mut self,
        path: &Path,
        caption: &str,
        url: &str,
        pal: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.image_tools.viewer.is_none() {
            self.image_tools.viewer = Some(Viewer::open(self, path, caption, url, cx));
        }
        let en = self.prefs.language.is_english();
        let viewer = self.image_tools.viewer.as_mut().unwrap();
        let count = viewer.slides.len();
        let current = &viewer.slides[viewer.at];
        let natural = *viewer
            .natural
            .get_or_insert_with(|| image::image_dimensions(&current.path).unwrap_or((0, 0)));
        let bitmap = natural.0 > 0 && natural.1 > 0;
        let natural = if bitmap { natural } else { (800, 600) };
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 82.).clamp(120., 810.);
        let height = (f32::from(viewport.height) - 265.).clamp(130., 680.);
        let (left, top, w, h) = viewer.zoom.fit((width, height), natural);
        let dpi = window.scale_factor();
        let native = Zoom::native((width, height), natural, dpi);
        let center = viewer.center.clone();
        let pane = div()
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first() {
                    center.set(point(
                        bounds.left() + bounds.size.width / 2.,
                        bounds.top() + bounds.size.height / 2.,
                    ));
                }
            })
            .id("image-lightbox-view")
            .relative()
            .overflow_hidden()
            .w(px(width))
            .h(px(height))
            .bg(Palette::hsla(pal.rail()))
            .rounded(px(8.))
            .when(viewer.drag.is_some(), |d| d.cursor_grabbing())
            .when(viewer.drag.is_none(), |d| d.cursor_grab())
            .on_scroll(cx.listener(|wb, ev: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                if let Some(v) = &mut wb.image_tools.viewer {
                    let center = v.center.get();
                    let anchor = (
                        f32::from(ev.position.x - center.x),
                        f32::from(ev.position.y - center.y),
                    );
                    let dy = f32::from(ev.delta.pixel_delta(px(30.)).y);
                    v.zoom.around((dy * 0.006).clamp(-0.55, 0.55).exp(), anchor);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(v) = &mut wb.image_tools.viewer {
                        if ev.click_count >= 2 {
                            v.zoom = Zoom::default();
                            v.drag = None;
                        } else {
                            v.drag = Some(ev.position);
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|wb, ev: &MouseMoveEvent, _, cx| {
                if let Some(v) = &mut wb.image_tools.viewer
                    && let Some(previous) = v.drag.take()
                {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        v.zoom.offset.0 += f32::from(ev.position.x - previous.x);
                        v.zoom.offset.1 += f32::from(ev.position.y - previous.y);
                        v.drag = Some(ev.position);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_image_pan))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_image_pan))
            .child(div().absolute().inset_0())
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(w))
                    .h(px(h))
                    .child(
                        gpui_kit::img(current.path.clone())
                            .w(px(w))
                            .h(px(h))
                            .aspect_ratio(w / h)
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        let copy = current.url.clone();
        let label = if current.caption.is_empty() {
            refs::display_url(&current.url)
        } else {
            current.caption.clone()
        };
        let action = |id: &'static str, key: &'static str, text: &'static str| {
            UiButton::new(id, text, pal)
                .tone(ButtonTone::Secondary)
                .disabled(count < 2 && matches!(key, "left" | "right"))
                .on_click(cx.listener(move |wb, _, _, c| {
                    wb.image_lightbox_key(key, c);
                }))
        };
        let entity = cx.entity();
        let scale = if bitmap {
            format!(
                "{} × {} px  ·  {:.0}%",
                natural.0,
                natural.1,
                100. * w * dpi / natural.0 as f32
            )
        } else {
            format!("{:.0}%", viewer.zoom.scale * 100.)
        };
        let title = format!(
            "{}   {}/{}  ·  {scale}",
            tr_image(en, "图片预览", "Image preview"),
            viewer.at + 1,
            count,
        );
        UiDialog::new("image-lightbox", title, pal)
            .width(860.)
            .on_dismiss(move |w, cx| entity.update(cx, |wb, c| wb.close_image_lightbox(w, c)))
            .child(pane)
            .child(
                div()
                    .flex()
                    .gap(px(14.))
                    .items_center()
                    .text_size(px(13.))
                    .text_color(rgb(pal.muted))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(tr_image(
                        en,
                        "滚轮缩放 · 拖动平移 · 双击复位",
                        "Scroll to zoom · Drag to pan · Double-click to fit",
                    )),
            )
            .footer_action(action(
                "lightbox-prev",
                "left",
                tr_image(en, "上一张", "Previous"),
            ))
            .footer_action(action(
                "lightbox-next",
                "right",
                tr_image(en, "下一张", "Next"),
            ))
            .footer_action(action("lightbox-minus", "-", "−"))
            .footer_action(action("lightbox-fit", "0", tr_image(en, "适应窗口", "Fit")))
            .footer_action(
                UiButton::new("lightbox-native", "1:1", pal)
                    .disabled(!bitmap)
                    .on_click(cx.listener(move |wb, _, _, c| {
                        if let Some(v) = &mut wb.image_tools.viewer {
                            v.zoom = native;
                            v.drag = None;
                            c.notify();
                        }
                    })),
            )
            .footer_action(action("lightbox-plus", "+", "+"))
            .footer_action(
                UiButton::new(
                    "lightbox-reveal",
                    tr_image(en, "在文件夹中显示", "Show in folder"),
                    pal,
                )
                .disabled(!current.path.is_file())
                .on_click({
                    let reveal = current.path.clone();
                    cx.listener(move |_, _, _, c| c.reveal_path(&system_open_path(&reveal)))
                }),
            )
            .footer_action(
                UiButton::new(
                    "lightbox-crop-edit",
                    tr_image(en, "裁剪与编辑", "Crop / Edit"),
                    pal,
                )
                .on_click({
                    let edit_url = current.url.clone();
                    cx.listener(move |wb, _, w, c| {
                        wb.close_image_lightbox(w, c);
                        wb.open_image_tools_for_edit(&edit_url, w, c);
                    })
                }),
            )
            .footer_action(
                UiButton::new(
                    "lightbox-copy",
                    tr_image(en, "复制地址", "Copy source"),
                    pal,
                )
                .on_click(cx.listener(move |wb, _, _, c| {
                    c.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    wb.show_toast(
                        FeedbackTone::Success,
                        tr_image(en, "已复制地址", "Copied source"),
                        c,
                    );
                })),
            )
            .footer_action(
                UiButton::new("lightbox-close", tr_image(en, "关闭", "Close"), pal)
                    .tone(ButtonTone::Primary)
                    .on_click(cx.listener(|wb, _, w, c| wb.close_image_lightbox(w, c))),
            )
            .into_any_element()
    }

    fn end_image_pan(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.image_tools.viewer
            && viewer.drag.take().is_some()
        {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_preserves_pointer_and_prevents_panning_offscreen() {
        let mut zoom = Zoom::default();
        zoom.around(2., (70., -20.));
        assert_eq!(zoom.offset, (-70., 20.));
        let (left, top, w, h) = zoom.fit((400., 300.), (800, 600));
        assert_eq!((left, top, w, h), (-270., -130., 800., 600.));
        zoom.offset = (1e6, -1e6);
        let (left, top, _, _) = zoom.fit((400., 300.), (800, 600));
        assert_eq!((left, top), (0., -300.));
        zoom.around(0.01, (0., 0.));
        zoom.fit((400., 300.), (800, 600));
        assert_eq!(zoom.offset, (0., 0.));
        assert_eq!(zoom.scale, 0.2);
    }

    #[test]
    fn native_size_uses_one_screen_pixel_per_source_pixel_at_high_dpi() {
        let viewport = (768., 432.);
        let dpi = 2.;
        for dimensions in [(128, 72), (3840, 2160), (1024, 16384)] {
            let mut zoom = Zoom::native(viewport, dimensions, dpi);
            let (_, _, w, h) = zoom.fit(viewport, dimensions);
            assert!((w * dpi - dimensions.0 as f32).abs() < 0.1);
            assert!((h * dpi - dimensions.1 as f32).abs() < 0.1);
        }
    }
    #[test]
    fn stepping_wraps_and_resets_zoom_and_position() {
        let mut viewer = Viewer {
            slides: ["a", "b"]
                .map(|url| Slide {
                    url: url.into(),
                    caption: String::new(),
                    path: url.into(),
                })
                .into(),
            at: 0,
            zoom: Zoom::default(),
            drag: None,
            center: Rc::new(Cell::new(point(px(0.), px(0.)))),
            natural: Some((640, 480)),
        };
        assert!(viewer.key("+"));
        assert!(viewer.key("left"));
        assert_eq!(viewer.at, 1);
        assert_eq!(viewer.zoom, Zoom::default());
        assert!(viewer.natural.is_none());
        assert!(viewer.key("right"));
        assert_eq!(viewer.at, 0);
        assert!(!viewer.key("escape"));
    }
}
