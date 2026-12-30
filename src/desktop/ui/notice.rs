use crate::desktop::theme::{Palette, RADIUS_LG};
use crate::desktop::ui::ui_icon;
use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FeedbackTone {
    Info,
    Success,
    Warning,
    Error,
}

impl FeedbackTone {
    fn colors(self, pal: Palette) -> (u32, IconName) {
        match self {
            Self::Info => (pal.info(), IconName::Info),
            Self::Success => (pal.success, IconName::CircleCheck),
            Self::Warning => (pal.warning, IconName::TriangleAlert),
            Self::Error => (pal.danger, IconName::CircleX),
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct UiInlineNotice {
    tone: FeedbackTone,
    message: SharedString,
    palette: Palette,
}

impl UiInlineNotice {
    pub fn new(tone: FeedbackTone, message: impl Into<SharedString>, palette: Palette) -> Self {
        Self {
            tone,
            message: message.into(),
            palette,
        }
    }
}

impl RenderOnce for UiInlineNotice {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let (color, icon) = self.tone.colors(pal);
        let ui_sz = f32::from(cx.theme().font_size).clamp(12.5, 14.5);
        div()
            .w_full()
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(RADIUS_LG))
            .bg(Palette::hsla_alpha(
                color,
                if pal.dark { 0.14 } else { 0.08 },
            ))
            .border_1()
            .border_color(Palette::hsla_alpha(
                color,
                if pal.dark { 0.32 } else { 0.24 },
            ))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(ui_icon(icon, 15.5, color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(ui_sz))
                    .line_height(px(ui_sz * 1.5))
                    .text_color(Palette::hsla(pal.ink))
                    .child(self.message),
            )
    }
}

#[derive(IntoElement)]
pub(crate) struct UiToast {
    tone: FeedbackTone,
    message: SharedString,
    palette: Palette,
    available_width: f32,
}

impl UiToast {
    pub fn new(
        tone: FeedbackTone,
        message: impl Into<SharedString>,
        palette: Palette,
        available_width: f32,
    ) -> Self {
        Self {
            tone,
            message: message.into(),
            palette,
            available_width,
        }
    }
}

impl RenderOnce for UiToast {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fp = self.palette.floating();
        let (color, icon) = self.tone.colors(fp);
        let ui_sz = f32::from(cx.theme().font_size).clamp(12.5, 14.5);
        div()
            .max_w(px(self.available_width.min(460.)))
            .px(px(14.0))
            .py(px(9.0))
            .rounded(px(RADIUS_LG))
            .bg(Palette::hsla(fp.paper))
            .border_1()
            .border_color(self.palette.floating_border())
            .shadow_md()
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(ui_icon(icon, 15.5, color))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(ui_sz))
                    .line_height(px(ui_sz * 1.5))
                    .text_color(Palette::hsla(fp.ink))
                    .child(self.message),
            )
    }
}
