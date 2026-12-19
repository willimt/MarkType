use crate::desktop::theme::RADIUS_MD;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::{App, Entity, IntoElement, RenderOnce, Styled, Window, px, svg};

#[derive(IntoElement)]
pub(crate) struct UiTextField {
    state: Entity<InputState>,
    small: bool,
    search: bool,
    on_rail: bool,
}

impl UiTextField {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            small: false,
            search: false,
            on_rail: false,
        }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn search(mut self) -> Self {
        self.search = true;
        self
    }

    pub fn on_rail(mut self) -> Self {
        self.on_rail = true;
        self
    }
}

impl RenderOnce for UiTextField {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let fill = if self.on_rail {
            theme
                .colors
                .background
                .opacity(if dark { 0.52 } else { 0.86 })
        } else {
            theme.colors.muted.opacity(if dark { 0.58 } else { 0.52 })
        };
        let mut input = Input::new(&self.state).rounded(px(RADIUS_MD)).bg(fill);
        if self.small {
            input = input
                .small()
                .h(px(28.0))
                .px(px(9.0))
                .py(px(0.0))
                .text_size(px(12.5));
        } else {
            input = input.h(px(34.0)).px(px(11.0)).py(px(0.0));
        }
        if self.search {
            let icon_size = if self.small { 13.0 } else { 14.0 };
            let icon_color = theme.colors.muted_foreground.opacity(0.72);
            input = input
                .prefix(
                    svg()
                        .path(IconName::Search.path())
                        .flex_shrink_0()
                        .size(px(icon_size))
                        .text_color(icon_color),
                )
                .cleanable(true);
        }
        input
    }
}
