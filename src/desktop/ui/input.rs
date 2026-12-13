use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{App, Entity, IntoElement, RenderOnce, Window};

#[derive(IntoElement)]
pub(crate) struct UiTextField {
    state: Entity<InputState>,
    small: bool,
}

impl UiTextField {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            small: false,
        }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
}

impl RenderOnce for UiTextField {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let input = Input::new(&self.state);
        if self.small { input.small() } else { input }
    }
}
