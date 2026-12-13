use crate::desktop::theme::Palette;
use crate::desktop::ui::ui_icon;
use gpui_kit::assets::IconName;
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
            Self::Info => (pal.accent, IconName::Info),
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
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let (color, icon) = self.tone.colors(pal);
        div()
            .w_full()
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .bg(Palette::hsla_alpha(color, 0.12))
            .border_1()
            .border_color(Palette::hsla_alpha(color, 0.35))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(ui_icon(icon, 15.5, color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.5))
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
}

impl UiToast {
    pub fn new(tone: FeedbackTone, message: impl Into<SharedString>, palette: Palette) -> Self {
        Self {
            tone,
            message: message.into(),
            palette,
        }
    }
}

impl RenderOnce for UiToast {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let (color, icon) = self.tone.colors(pal);
        div()
            .px(px(14.0))
            .py(px(9.0))
            .rounded(px(999.0))
            .bg(Palette::hsla(pal.paper))
            .border_1()
            .border_color(Palette::hsla(pal.border))
            .shadow_md()
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(ui_icon(icon, 15.5, color))
            .child(
                div()
                    .text_size(px(13.5))
                    .text_color(Palette::hsla(pal.ink))
                    .child(self.message),
            )
    }
}
