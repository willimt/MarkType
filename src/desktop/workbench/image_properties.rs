//! Keep the draft in the modal. Only Apply writes to the original image.

use super::*;
use crate::desktop::ui::UiSegmented;
use crate::desktop::writer::CardTarget;
use crate::image_size::MAX_IMAGE_WIDTH;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::{EntityId, SharedString};

#[derive(Clone, PartialEq)]
pub(crate) struct ImageProperties {
    owner: EntityId,
    target: CardTarget,
    pub(super) src: Entity<InputState>,
    caption: Entity<TextareaState>,
    width: Entity<InputState>,
    align: Option<&'static str>,
}

struct ImageEdit {
    writer: Entity<Writer>,
    pos: usize,
    src: SharedString,
    caption: SharedString,
    width: Option<u32>,
}

fn parse_width(input: &str) -> Result<Option<u32>, ()> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    if input.bytes().all(|b| b.is_ascii_digit())
        && let Ok(width @ 1..=MAX_IMAGE_WIDTH) = input.parse()
    {
        return Ok(Some(width));
    }
    Err(())
}

impl ImageProperties {
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.src.read(cx).is_composing()
            || self.caption.read(cx).is_composing()
            || self.width.read(cx).is_composing()
    }

    pub(super) fn input_focused(&self, window: &Window, cx: &App) -> bool {
        self.src.read(cx).focus_handle(cx).is_focused(window)
            || self.caption.read(cx).focus_handle(cx).is_focused(window)
            || self.width.read(cx).focus_handle(cx).is_focused(window)
    }

    fn validate(&self, wb: &Workbench, cx: &App) -> Result<ImageEdit, &'static str> {
        let english = wb.prefs.language.is_english();
        let stale = if english {
            "The document changed or is read-only. Reopen the image in writing mode."
        } else {
            "文稿已变化或处于只读模式，请在写作模式下重新打开图片属性。"
        };
        let tab = wb.tabs.get(wb.active_tab).ok_or(stale)?;
        let writer = tab.writer.read(cx);
        if tab.writer.entity_id() != self.owner || !writer.is_prose_mode() {
            return Err(stale);
        }
        let pos = self.target.resolve(&writer.prose).ok_or(stale)?;
        let src = self.src.read(cx).value();
        if src.trim().is_empty() || src.contains(['\r', '\n', '\0']) {
            return Err(if english {
                "Enter an image path or URL."
            } else {
                "请输入图片路径或网址。"
            });
        }
        let caption = self.caption.read(cx).value();
        if caption.contains('\0') {
            return Err(if english {
                "Remove the null character from the caption."
            } else {
                "请删除图注中的空字符。"
            });
        }
        let width = parse_width(&self.width.read(cx).value()).map_err(|_| {
            if english {
                "Use a whole number from 1 to 12000 or leave the width blank."
            } else {
                "宽度须为 1 到 12000 之间的整数，留空则自适应。"
            }
        })?;
        Ok(ImageEdit {
            writer: tab.writer.clone(),
            pos,
            src,
            caption,
            width,
        })
    }
}

impl Workbench {
    pub(super) fn open_image_properties(
        &mut self,
        owner: EntityId,
        pos: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let writer = tab.writer.read(cx);
        if tab.writer.entity_id() != owner
            || !writer.is_prose_mode()
            || Self::is_blocking_overlay(&self.overlay)
        {
            return;
        }
        let Some(node) = writer
            .prose
            .doc()
            .node_at(pos)
            .filter(|n| n.ty().name() == "image")
        else {
            return;
        };
        let target = writer.card_target(pos);
        let attr = |name: &str| {
            node.attrs()
                .get(name)
                .and_then(|v| v.as_str())
                .unwrap_or("")
        };
        let align = match attr("align") {
            "center" => Some("center"),
            "right" => Some("right"),
            _ => None,
        };
        let english = self.prefs.language.is_english();
        let src = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(attr("src").to_owned())
                .placeholder(if english {
                    "File path or HTTPS URL"
                } else {
                    "文件路径或 HTTPS 网址"
                })
        });
        let caption = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .default_value(attr("alt").to_owned())
                .placeholder(if english { "Optional" } else { "选填" })
        });
        let width = cx.new(|cx| {
            let value = node
                .attrs()
                .get("width")
                .and_then(|v| v.as_u64())
                .map_or_else(
                    || attr("width").trim_end_matches("px").to_owned(),
                    |w| w.to_string(),
                );
            InputState::new(window, cx)
                .default_value(value)
                .placeholder(if english { "Auto" } else { "自适应" })
        });
        // The overlay owns these fields, so Escape and backdrop dismissal also
        // discard the subscriptions. Enter inside the caption inserts a line.
        for field in [&src, &width] {
            cx.subscribe_in(field, window, |wb, field, ev: &InputEvent, w, cx| {
                if let OverlayKind::ImageProperties(form) = &wb.overlay
                    && (field == &form.src || field == &form.width)
                {
                    match ev {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } => wb.apply_image_properties(w, cx),
                        _ => {}
                    }
                }
            })
            .detach();
        }
        cx.subscribe(&caption, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.overlay = OverlayKind::ImageProperties(ImageProperties {
            owner,
            target,
            src,
            caption,
            width,
            align,
        });
        cx.notify();
    }

    fn dismiss_image_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, OverlayKind::ImageProperties(_)) {
            self.overlay = OverlayKind::None;
            self.focus_tab(self.active_tab, window, cx);
            cx.notify();
        }
    }

    fn apply_image_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let OverlayKind::ImageProperties(form) = &self.overlay else {
            return;
        };
        let Ok(edit) = form.validate(self, cx) else {
            cx.notify();
            return;
        };
        edit.writer.update(cx, |writer, cx| {
            // A standalone image's selected card is its parent paragraph.
            let selected = writer.selected_card_pos();
            if writer.prose.set_image_properties(
                edit.pos,
                edit.src.trim(),
                &edit.caption,
                edit.width,
                form.align,
            ) {
                writer.selected_card = selected.map(|pos| writer.card_target(pos));
                writer.after_prose_edit(window, cx);
                writer.reveal = false;
            }
        });
        self.dismiss_image_properties(window, cx);
    }

    pub(super) fn render_image_properties(
        &self,
        form: &ImageProperties,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> UiDialog {
        let english = self.prefs.language.is_english();
        let label = |zh: &'static str, en: &'static str| if english { en } else { zh };
        let field = |name: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .text_size(px(13.5))
                .text_color(Palette::hsla(pal.muted))
                .child(name)
        };
        let mut align = UiSegmented::new("image-props-alignment", pal);
        for (value, name) in [
            (None, label("左对齐", "Left")),
            (Some("center"), label("居中", "Center")),
            (Some("right"), label("右对齐", "Right")),
        ] {
            let entity = cx.entity();
            align = align.item(name, form.align == value, move |_, cx| {
                entity.update(cx, |wb, cx| {
                    if let OverlayKind::ImageProperties(form) = &mut wb.overlay {
                        form.align = value;
                        cx.notify();
                    }
                });
            });
        }
        let error = form.validate(self, cx).err();
        let entity = cx.entity();
        let dialog = UiDialog::new(
            "image-properties",
            label("图片属性", "Image properties"),
            pal,
        )
        .width(500.0)
        .on_dismiss(move |w, cx| entity.update(cx, |wb, cx| wb.dismiss_image_properties(w, cx)))
        .child(field(label("图片地址", "Image source")).child(UiTextField::new(&form.src)))
        .child(
            field(label("图注 / 替代文本", "Caption / alt text"))
                .child(Textarea::new(&form.caption)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(20.0))
                .child(
                    field(label("宽度（px）", "Width (px)"))
                        .flex_1()
                        .min_w(px(105.0))
                        .child(UiTextField::new(&form.width)),
                )
                .child(field(label("对齐方式", "Alignment")).child(align)),
        )
        .footer_action(
            UiButton::new("image-props-cancel", label("取消", "Cancel"), pal)
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(|wb, _, w, cx| wb.dismiss_image_properties(w, cx))),
        )
        .footer_action(
            UiButton::new("image-props-apply", label("应用", "Apply"), pal)
                .tone(ButtonTone::Primary)
                .disabled(error.is_some())
                .on_click(cx.listener(|wb, _, w, cx| wb.apply_image_properties(w, cx))),
        );
        if let Some(message) = error {
            dialog.child(UiInlineNotice::new(FeedbackTone::Error, message, pal))
        } else {
            dialog
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_width;

    #[test]
    fn image_width_can_be_auto_or_whole_pixels() {
        assert_eq!(parse_width("  "), Ok(None));
        assert_eq!(parse_width("1"), Ok(Some(1)));
        assert_eq!(parse_width(" 640 "), Ok(Some(640)));
        assert_eq!(parse_width("12000"), Ok(Some(12000)));
        for value in [
            "0",
            "+2",
            "-10",
            "1.5",
            "12001",
            "500px",
            "10%",
            "4294967296",
        ] {
            assert_eq!(parse_width(value), Err(()), "{value}");
        }
    }
}
