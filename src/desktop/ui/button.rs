use crate::desktop::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Disableable, Sizable, Size};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{App, ClickEvent, ElementId, IntoElement, RenderOnce, SharedString, Styled, Window};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonTone {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonScale {
    Sm,
    Md,
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct UiButton {
    id: ElementId,
    label: SharedString,
    icon: Option<IconName>,
    editor_icon: Option<SharedString>,
    tooltip: Option<SharedString>,
    tone: ButtonTone,
    scale: ButtonScale,
    palette: Palette,
    disabled: bool,
    full_width: bool,
    on_click: Option<ClickHandler>,
}

impl UiButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, palette: Palette) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            editor_icon: None,
            tooltip: None,
            tone: ButtonTone::Secondary,
            scale: ButtonScale::Md,
            palette,
            disabled: false,
            full_width: false,
            on_click: None,
        }
    }

    pub fn tone(mut self, tone: ButtonTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn scale(mut self, scale: ButtonScale) -> Self {
        self.scale = scale;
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

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UiButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut btn = Button::new(self.id)
            .label(self.label)
            .with_size(match self.scale {
                ButtonScale::Sm => Size::Small,
                ButtonScale::Md => Size::Medium,
            })
            .disabled(self.disabled)
            .tab_stop(!self.disabled);

        if let Some(ic) = self.icon {
            btn = btn.icon(ic);
        } else if let Some(name) = self.editor_icon {
            btn = btn.icon(crate::desktop::assets::icon(name.as_ref()));
        }

        if let Some(tip) = self.tooltip {
            btn = btn.tooltip(tip);
        }

        let pal = self.palette;
        btn = match self.tone {
            ButtonTone::Primary => btn.primary(),
            ButtonTone::Secondary => btn
                .outline()
                .bg(Palette::hsla(pal.paper))
                .border_color(pal.hairline_border())
                .when(!self.disabled, |b| b.text_color(Palette::hsla(pal.ink))),
            ButtonTone::Ghost => btn
                .ghost()
                .when(!self.disabled, |b| b.text_color(Palette::hsla(pal.ink))),
            ButtonTone::Danger => btn.danger(),
        };

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            btn = btn.on_click(move |ev, w, cx| cb(ev, w, cx));
        }
        btn.when(self.full_width, |b| b.w_full())
            .when(!self.disabled, |b| b.cursor_pointer())
    }
}
