use crate::desktop::assets::icon;
use crate::desktop::theme::{Palette, RADIUS_LG, RADIUS_MD, RADIUS_SM, mix_rgb};
use crate::desktop::ui::{BoolCb, UiCb};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgb, svg,
};
use std::rc::Rc;

pub(crate) fn ui_icon(icon: IconName, size: f32, color: u32) -> impl IntoElement {
    svg()
        .path(icon.path())
        .flex_shrink_0()
        .size(px(size))
        .text_color(Palette::hsla(color))
}

#[derive(IntoElement)]
pub(crate) struct UiSwitch {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    on_toggle: Option<BoolCb>,
}

impl UiSwitch {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: None,
            on_toggle: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UiSwitch {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut sw = Switch::new(self.id).checked(self.checked);
        if let Some(lbl) = self.label {
            sw = sw.label(lbl);
        }
        if let Some(cb) = self.on_toggle {
            sw = sw.on_click(move |checked, w, cx| cb(*checked, w, cx));
        }
        sw
    }
}

#[derive(IntoElement)]
pub(crate) struct UiKbd {
    text: SharedString,
    palette: Palette,
    keycap: bool,
    compact: bool,
    active: bool,
    max_width: Option<f32>,
}

impl UiKbd {
    pub fn new(text: impl Into<SharedString>, palette: Palette) -> Self {
        Self {
            text: text.into(),
            palette,
            keycap: false,
            compact: false,
            active: false,
            max_width: None,
        }
    }

    pub fn keycap(mut self) -> Self {
        self.keycap = true;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = Some(width);
        self
    }
}

impl RenderOnce for UiKbd {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui_sz = f32::from(cx.theme().font_size).clamp(12.5, 14.5);
        if self.keycap {
            let mut kbd = Kbd::label(self.text)
                .outline()
                .shadow_xs()
                .h(px(if self.compact { 20.0 } else { 23.0 }))
                .min_w(px(if self.compact { 20.0 } else { 23.0 }))
                .px(px(if self.compact { 5.0 } else { 7.0 }))
                .py(px(0.0))
                .rounded(px(if self.compact { RADIUS_SM } else { RADIUS_MD }))
                .flex()
                .items_center()
                .justify_center()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(px(if self.compact {
                    (ui_sz - 2.0).max(11.0)
                } else {
                    (ui_sz - 1.5).max(11.5)
                }))
                .whitespace_nowrap();
            if self.active {
                let surface = mix_rgb(
                    self.palette.paper,
                    self.palette.ink,
                    if self.palette.dark { 0.10 } else { 0.05 },
                );
                kbd = kbd
                    .bg(rgb(surface))
                    .border_color(Palette::hsla(self.palette.accent))
                    .text_color(Palette::hsla(
                        self.palette.text_on_tint(self.palette.accent),
                    ));
            }
            return kbd.into_any_element();
        }
        div()
            .when_some(self.max_width, |d, mw| {
                d.max_w(px(mw)).flex_shrink_0().truncate()
            })
            .px(px(if self.compact { 4.5 } else { 6.0 }))
            .py(px(if self.compact { 1.0 } else { 2.0 }))
            .rounded(px(RADIUS_SM))
            .bg(if self.active {
                self.palette
                    .accent_soft_alpha(if self.palette.dark { 0.22 } else { 0.12 })
            } else {
                Palette::hsla(self.palette.surface)
            })
            .border_1()
            .border_color(if self.active {
                self.palette.accent_soft_alpha(0.45)
            } else {
                self.palette.hairline_border()
            })
            .text_size(px((ui_sz - 1.0).max(12.0)))
            .text_color(if self.active {
                Palette::hsla(self.palette.text_on_tint(self.palette.accent))
            } else {
                Palette::hsla(self.palette.quiet_text())
            })
            .child(self.text)
            .into_any_element()
    }
}

type StepHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Integrated bordered numeric stepper (`-  16 px  +`) using native GPUI Kit
/// ghost [`Button`] controls with fixed-width value readout and disabled bounds.
#[derive(IntoElement)]
pub(crate) struct UiStepper {
    dec_id: ElementId,
    inc_id: ElementId,
    value_text: SharedString,
    dec_label: SharedString,
    inc_label: SharedString,
    can_dec: bool,
    can_inc: bool,
    palette: Palette,
    on_dec: Option<StepHandler>,
    on_inc: Option<StepHandler>,
}

impl UiStepper {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dec_id: impl Into<ElementId>,
        inc_id: impl Into<ElementId>,
        value_text: impl Into<SharedString>,
        dec_label: impl Into<SharedString>,
        inc_label: impl Into<SharedString>,
        can_dec: bool,
        can_inc: bool,
        palette: Palette,
    ) -> Self {
        Self {
            dec_id: dec_id.into(),
            inc_id: inc_id.into(),
            value_text: value_text.into(),
            dec_label: dec_label.into(),
            inc_label: inc_label.into(),
            can_dec,
            can_inc,
            palette,
            on_dec: None,
            on_inc: None,
        }
    }

    pub fn on_dec(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_dec = Some(Rc::new(f));
        self
    }

    pub fn on_inc(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_inc = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UiStepper {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.palette;
        let divider = Palette::hsla_alpha(p.edge(), 0.55);
        let ui_sz = f32::from(cx.theme().font_size).clamp(12.5, 14.5);

        let make_btn = |id: ElementId,
                        glyph: &'static str,
                        label: SharedString,
                        enabled: bool,
                        is_left: bool,
                        handler: Option<StepHandler>| {
            let mut b = Button::new(id)
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .p(px(0.0))
                .when(is_left, |b| b.rounded_l(px(RADIUS_MD)).rounded_r(px(0.0)))
                .when(!is_left, |b| b.rounded_r(px(RADIUS_MD)).rounded_l(px(0.0)))
                .disabled(!enabled)
                .accessibility_label(label.clone())
                .tooltip(label)
                .child(icon(glyph).with_size(px(13.0)));
            if let Some(cb) = handler {
                b = b.on_click(move |ev, w, c| cb(ev, w, c));
            }
            b
        };

        div()
            .h(px(30.0))
            .rounded(px(RADIUS_MD))
            .bg(rgb(p.paper))
            .border_1()
            .border_color(p.hairline_border())
            .flex()
            .items_center()
            .overflow_hidden()
            .child(make_btn(
                self.dec_id,
                "minus",
                self.dec_label,
                self.can_dec,
                true,
                self.on_dec,
            ))
            .child(div().w(px(1.0)).h(px(16.0)).bg(divider))
            .child(
                div()
                    .min_w(px(54.0))
                    .px(px(6.0))
                    .text_center()
                    .text_size(px(ui_sz))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(p.ink))
                    .child(self.value_text),
            )
            .child(div().w(px(1.0)).h(px(16.0)).bg(divider))
            .child(make_btn(
                self.inc_id,
                "plus",
                self.inc_label,
                self.can_inc,
                false,
                self.on_inc,
            ))
    }
}

pub(crate) struct SegmentedItem {
    pub label: SharedString,
    pub active: bool,
    pub on_select: UiCb,
}

#[derive(IntoElement)]
pub(crate) struct UiSegmented {
    id: ElementId,
    items: Vec<SegmentedItem>,
    palette: Palette,
}

impl UiSegmented {
    pub fn new(id: impl Into<ElementId>, palette: Palette) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            palette,
        }
    }

    pub fn item(
        mut self,
        label: impl Into<SharedString>,
        active: bool,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.items.push(SegmentedItem {
            label: label.into(),
            active,
            on_select: Rc::new(on_select),
        });
        self
    }
}

impl RenderOnce for UiSegmented {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = self.palette;
        let ui_sz = f32::from(cx.theme().font_size).clamp(12.5, 14.5);
        let mut row = div()
            .id(self.id)
            .occlude()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(2.5))
            .rounded(px(RADIUS_LG))
            .bg(Palette::hsla(pal.surface))
            .border_1()
            .border_color(pal.hairline_border())
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });

        for (idx, item) in self.items.into_iter().enumerate() {
            let cb = item.on_select;
            let bg = if item.active {
                Palette::hsla(pal.paper)
            } else {
                gpui_kit::transparent_black()
            };
            let fg = if item.active {
                Palette::hsla(pal.ink)
            } else {
                Palette::hsla(pal.muted)
            };
            let pressed_bg = Palette::hsla(pal.pressed());
            row = row.child(
                div()
                    .id(("seg", idx))
                    .px(px(12.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_MD))
                    .bg(bg)
                    .when(item.active, |d| {
                        d.border_1()
                            .border_color(pal.hairline_border())
                            .shadow_xs()
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .text_size(px(ui_sz))
                    .text_color(fg)
                    .cursor_pointer()
                    .when(!item.active, |d| {
                        d.hover(move |s| s.bg(Palette::hsla(pal.hover)))
                            .active(move |s| s.bg(pressed_bg))
                    })
                    .on_click(move |_, w, cx| cb(w, cx))
                    .child(item.label),
            );
        }
        row
    }
}
