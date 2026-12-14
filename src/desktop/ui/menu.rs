use crate::desktop::theme::Palette;
use crate::desktop::ui::{UiCb, ui_icon};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use std::rc::Rc;

#[derive(IntoElement)]
pub(crate) struct UiMenu {
    id: ElementId,
    width: f32,
    max_height: Option<f32>,
    scroll: Option<ScrollHandle>,
    palette: Palette,
    rows: Vec<AnyElement>,
}

impl UiMenu {
    pub fn new(id: impl Into<ElementId>, palette: Palette) -> Self {
        Self {
            id: id.into(),
            width: 230.0,
            max_height: None,
            scroll: None,
            palette,
            rows: Vec::new(),
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn max_height(mut self, max_h: f32) -> Self {
        self.max_height = Some(max_h);
        self
    }

    pub fn track_scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    pub fn item(mut self, el: impl IntoElement) -> Self {
        self.rows.push(el.into_any_element());
        self
    }

    pub fn separator(mut self) -> Self {
        let pal = self.palette;
        self.rows.push(
            div()
                .h(px(1.0))
                .my(px(4.0))
                .bg(Palette::hsla(pal.border))
                .into_any_element(),
        );
        self
    }
}

impl RenderOnce for UiMenu {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let mut menu = div()
            .id(self.id)
            .occlude()
            .w(px(self.width))
            .when_some(self.max_height, |d, mh| d.max_h(px(mh)).overflow_y_scroll())
            .when_some(self.scroll.as_ref(), |d, handle| d.track_scroll(handle))
            .rounded(px(12.0))
            .bg(Palette::hsla(pal.paper))
            .border_1()
            .border_color(Palette::hsla_alpha(pal.border, 0.85))
            .shadow_lg()
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation()
            })
            .on_mouse_down(gpui_kit::MouseButton::Right, |_, _, cx| {
                cx.stop_propagation()
            })
            .on_mouse_down(gpui_kit::MouseButton::Middle, |_, _, cx| {
                cx.stop_propagation()
            })
            .on_scroll(|_, _, cx| cx.stop_propagation());
        for r in self.rows {
            menu = menu.child(r);
        }
        menu
    }
}

#[derive(IntoElement)]
pub(crate) struct UiMenuRow {
    id: ElementId,
    label: SharedString,
    shortcut: Option<SharedString>,
    icon: Option<IconName>,
    reserve_icon: bool,
    active: bool,
    palette: Palette,
    on_click: Option<UiCb>,
}

impl UiMenuRow {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, palette: Palette) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            shortcut: None,
            icon: None,
            reserve_icon: false,
            active: false,
            palette,
            on_click: None,
        }
    }

    pub fn shortcut(mut self, sc: impl Into<SharedString>) -> Self {
        self.shortcut = Some(sc.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn icon_spacer(mut self) -> Self {
        self.reserve_icon = true;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UiMenuRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let cb = self.on_click;
        let mut row = div()
            .id(self.id)
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(7.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .cursor_pointer()
            .when(self.active, |d| d.bg(Palette::hsla(pal.hover)))
            .hover(move |s| s.bg(Palette::hsla(pal.hover)));

        if let Some(cb) = cb {
            row = row.on_click(move |_, w, cx| cb(w, cx));
        }

        let mut left = div().min_w_0().flex().items_center().gap(px(8.0));
        if let Some(ic) = self.icon {
            left = left.child(ui_icon(ic, 14.5, pal.muted));
        } else if self.reserve_icon {
            left = left.child(div().w(px(14.5)).h(px(14.5)).flex_shrink_0());
        }
        left = left.child(
            div()
                .truncate()
                .text_size(px(13.5))
                .font_weight(if self.active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(Palette::hsla(pal.ink))
                .child(self.label),
        );

        row = row.child(left);
        if let Some(sc) = self.shortcut {
            row = row.child(
                div()
                    .text_size(px(12.0))
                    .text_color(Palette::hsla_alpha(pal.muted, 0.85))
                    .child(sc),
            );
        }
        row
    }
}
