use crate::desktop::theme::{Palette, RADIUS_MD, RADIUS_XL};
use crate::desktop::ui::UiCb;
use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, px,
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let fp = pal.floating();
        let viewport = window.viewport_size();
        let compact = viewport.height < px(620.);
        let inset = if compact { 16. } else { 24. };
        let gap = if compact { 10. } else { 16. };
        let divider_gap = if compact { 8. } else { 12. };
        let dismiss = self.on_backdrop_click;
        let close_cb = dismiss.clone();
        let title_sz = (f32::from(cx.theme().font_size) + 2.5).clamp(15.0, 18.0);
        let backdrop_color = cx.theme().colors.overlay;
        let mut card = div()
            .id(self.id)
            .w(px(self.width))
            .max_w((viewport.width - px(32.0)).min(px(860.0)))
            .max_h(viewport.height - px(32.0))
            .rounded(px(RADIUS_XL))
            .bg(Palette::hsla(fp.paper))
            .border_1()
            .border_color(pal.floating_border())
            .shadow_lg()
            .p(px(inset))
            .flex()
            .flex_col()
            .gap(px(gap))
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation()
            })
            .child(
                div()
                    .flex_shrink_0()
                    .pb(px(divider_gap))
                    .border_b_1()
                    .border_color(Palette::hsla_alpha(fp.border, 0.52))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(title_sz))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(Palette::hsla(fp.ink))
                            .child(self.title),
                    )
                    .when_some(close_cb, |hdr, cb| {
                        hdr.child(
                            Button::new("dialog-header-close")
                                .ghost()
                                .size(px(28.0))
                                .p(px(0.0))
                                .rounded(px(RADIUS_MD))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .text_color(Palette::hsla(fp.muted))
                                .icon(IconName::X)
                                .on_click(move |_, w, cx| cb(w, cx)),
                        )
                    }),
            );

        let mut body = div()
            .id("dialog-body")
            .min_h_0()
            .min_w_0()
            .p(px(2.))
            .flex()
            .flex_col()
            .gap(px(gap))
            .overflow_y_scrollbar();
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
                .pt(px(divider_gap))
                .border_t_1()
                .border_color(Palette::hsla_alpha(fp.border, 0.52));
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
            .bg(backdrop_color)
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
