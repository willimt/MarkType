use crate::desktop::theme::Palette;
use crate::desktop::ui::UiCb;
use gpui_kit::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use std::rc::Rc;

#[derive(IntoElement)]
pub(crate) struct UiDialog {
    id: ElementId,
    title: SharedString,
    width: f32,
    palette: Palette,
    children: Vec<AnyElement>,
    footer: Vec<AnyElement>,
    on_backdrop_click: Option<UiCb>,
}

impl UiDialog {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, palette: Palette) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            width: 480.0,
            palette,
            children: Vec::new(),
            footer: Vec::new(),
            on_backdrop_click: None,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }

    pub fn footer_action(mut self, el: impl IntoElement) -> Self {
        self.footer.push(el.into_any_element());
        self
    }

    pub fn on_dismiss(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_backdrop_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UiDialog {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let viewport = window.viewport_size();
        let dismiss = self.on_backdrop_click;
        let mut card = div()
            .id(self.id)
            .w(px(self.width))
            .max_w((viewport.width - px(32.0)).min(px(860.0)))
            .max_h(viewport.height - px(32.0))
            .rounded(px(14.0))
            .bg(Palette::hsla(pal.paper))
            .border_1()
            .border_color(Palette::hsla(pal.border))
            .shadow_lg()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation()
            })
            .child(
                div()
                    .flex_shrink_0()
                    .pb(px(12.0))
                    .border_b_1()
                    .border_color(Palette::hsla_alpha(pal.border, 0.7))
                    .text_size(px(16.5))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(Palette::hsla(pal.ink))
                    .child(self.title),
            );

        let mut body = div()
            .id("dialog-body")
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .overflow_y_scroll();
        for child in self.children {
            body = body.child(div().flex_shrink_0().w_full().child(child));
        }
        card = card.child(body);

        if !self.footer.is_empty() {
            let mut row = div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .pt(px(12.0))
                .border_t_1()
                .border_color(Palette::hsla_alpha(pal.border, 0.7));
            for f in self.footer {
                row = row.child(f);
            }
            card = card.child(row);
        }

        div()
            .id("dialog-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(Palette::hsla_alpha(0x000000, 0.36))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(gpui_kit::MouseButton::Left, move |_, w, cx| {
                if let Some(ref cb) = dismiss {
                    cb(w, cx);
                }
            })
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(card)
    }
}
