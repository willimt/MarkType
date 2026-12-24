use crate::desktop::theme::{Palette, RADIUS_MD, RADIUS_XL};
use crate::desktop::ui::{UiCb, ui_icon};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Sizable};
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
        let fp = self.palette.floating();
        self.rows.push(
            div()
                .h(px(1.0))
                .my(px(4.0))
                .bg(Palette::hsla_alpha(fp.border, 0.52))
                .into_any_element(),
        );
        self
    }
}

impl RenderOnce for UiMenu {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let fp = self.palette.floating();
        let mut menu = div()
            .id(self.id)
            .occlude()
            .w(px(self.width))
            .rounded(px(RADIUS_XL))
            .bg(Palette::hsla(fp.paper))
            .border_1()
            .border_color(self.palette.floating_border())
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
        if let Some(mh) = self.max_height {
            if let Some(handle) = self.scroll.as_ref() {
                menu.max_h(px(mh))
                    .overflow_y_scroll()
                    .track_scroll(handle)
                    .vertical_scrollbar(handle)
                    .into_any_element()
            } else {
                menu.max_h(px(mh)).overflow_y_scrollbar().into_any_element()
            }
        } else {
            menu.into_any_element()
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct UiMenuRow {
    id: ElementId,
    label: SharedString,
    shortcut: Option<SharedString>,
    icon: Option<IconName>,
    editor_icon: Option<SharedString>,
    reserve_icon: bool,
    active: bool,
    danger: bool,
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
            editor_icon: None,
            reserve_icon: false,
            active: false,
            danger: false,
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

    pub fn editor_icon(mut self, name: impl Into<SharedString>) -> Self {
        self.editor_icon = Some(name.into());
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

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UiMenuRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fp = self.palette.floating();
        let cb = self.on_click;
        let ui_sz = f32::from(cx.theme().font_size).clamp(12.5, 14.5);
        let active_bg = fp.accent_soft_alpha(if fp.dark { 0.18 } else { 0.10 });
        let hover_bg = if self.danger {
            Palette::hsla_alpha(fp.danger, if fp.dark { 0.16 } else { 0.08 })
        } else {
            Palette::hsla(fp.hover)
        };
        let pressed_bg = Palette::hsla(fp.pressed());
        let icon_color = if self.danger {
            fp.danger
        } else if self.active {
            fp.accent
        } else {
            fp.muted
        };
        let text_color = if self.danger {
            fp.danger
        } else if self.active {
            fp.accent
        } else {
            fp.ink
        };
        let mut row = div()
            .id(self.id)
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(RADIUS_MD))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .cursor_pointer()
            .when(self.active && !self.danger, |d| d.bg(active_bg))
            .hover(move |s| s.bg(hover_bg))
            .active(move |s| s.bg(pressed_bg));

        if let Some(cb) = cb {
            row = row.on_click(move |_, w, cx| cb(w, cx));
        }

        let mut left = div().min_w_0().flex().items_center().gap(px(8.0));
        if let Some(ic) = self.icon {
            left = left.child(ui_icon(ic, 14.5, icon_color));
        } else if let Some(name) = self.editor_icon {
            left = left.child(
                crate::desktop::assets::icon(name.as_ref())
                    .with_size(px(14.5))
                    .text_color(Palette::hsla(icon_color)),
            );
        } else if self.reserve_icon {
            left = left.child(div().w(px(14.5)).h(px(14.5)).flex_shrink_0());
        }
        left = left.child(
            div()
                .truncate()
                .text_size(px(ui_sz))
                .font_weight(if self.active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(Palette::hsla(text_color))
                .child(self.label),
        );

        row = row.child(left);
        if let Some(sc) = self.shortcut {
            row = row.child(
                div()
                    .text_size(px((ui_sz - 1.5).max(11.0)))
                    .text_color(Palette::hsla_alpha(fp.muted, 0.85))
                    .child(sc),
            );
        }
        row
    }
}
