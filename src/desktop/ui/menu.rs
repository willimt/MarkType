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
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

type WeakAction = Weak<dyn Fn(&mut Window, &mut App)>;

/// Menus rebuild their visible rows on every frame. Weak callbacks let
/// keyboard activation reuse the live row action without retaining its owner.
#[derive(Default)]
pub(crate) struct MenuNavigation {
    scroll: ScrollHandle,
    selected: Cell<Option<usize>>,
    trigger: Cell<Option<usize>>,
    actions: RefCell<Vec<(usize, bool, WeakAction)>>,
}

impl MenuNavigation {
    pub fn reset(&self) {
        if self.selected.get().is_none() && self.actions.borrow().is_empty() {
            return;
        }
        self.selected.set(None);
        self.trigger.set(None);
        self.actions.borrow_mut().clear();
        self.scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
    }

    pub fn select(&self, index: usize) {
        self.selected.set(Some(index));
        self.scroll.scroll_to_item(index);
    }

    pub fn move_selection(&self, forward: bool) {
        let actions = self.actions.borrow();
        if actions.is_empty() {
            return;
        }
        let current = self
            .selected
            .get()
            .and_then(|index| actions.iter().position(|row| row.0 == index));
        let next = match (current, forward) {
            (Some(i), true) => (i + 1) % actions.len(),
            (Some(i), false) => (i + actions.len() - 1) % actions.len(),
            (None, true) => 0,
            (None, false) => actions.len() - 1,
        };
        self.select(actions[next].0);
    }

    pub fn action(&self, submenu_only: bool) -> Option<UiCb> {
        let index = self.selected.get()?;
        self.actions
            .borrow()
            .iter()
            .find(|(i, sub, _)| *i == index && (!submenu_only || *sub))
            .and_then(|(_, _, action)| action.upgrade())
    }

    pub fn trigger_y(&self) -> Option<f32> {
        let bounds = self.scroll.bounds_for_item(self.trigger.get()?)?;
        Some(f32::from(bounds.top() + self.scroll.offset().y))
    }
}

#[derive(IntoElement)]
pub(crate) struct UiMenu {
    id: ElementId,
    width: f32,
    max_height: Option<f32>,
    palette: Palette,
    rows: Vec<AnyElement>,
    navigation: Rc<MenuNavigation>,
}

impl UiMenu {
    pub fn new(id: impl Into<ElementId>, palette: Palette, nav: &Rc<MenuNavigation>) -> Self {
        nav.actions.borrow_mut().clear();
        nav.trigger.set(None);
        Self {
            id: id.into(),
            width: 230.0,
            max_height: None,
            palette,
            rows: Vec::new(),
            navigation: nav.clone(),
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn panel_width(&self) -> f32 {
        self.width
    }

    pub fn max_height(mut self, max_h: f32) -> Self {
        self.max_height = Some(max_h);
        self
    }

    pub fn item(mut self, mut row: UiMenuRow) -> Self {
        let nav = &self.navigation;
        if !row.disabled
            && let Some(action) = &row.on_click
        {
            let index = self.rows.len();
            let submenu = row.submenu.is_some();
            if submenu && row.active {
                nav.trigger.set(Some(index));
            }
            nav.actions
                .borrow_mut()
                .push((index, submenu, Rc::downgrade(action)));
            if let Some(selected) = nav.selected.get() {
                row.active = selected == index || (submenu && row.active);
            }
        }
        self.rows.push(row.into_any_element());
        self
    }

    pub fn separator(mut self) -> Self {
        let fp = self.palette.floating();
        self.rows.push(
            div()
                .h(px(1.0))
                .flex_shrink_0()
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
            let handle = &self.navigation.scroll;
            menu.max_h(px(mh))
                .overflow_y_scroll()
                .track_scroll(handle)
                .vertical_scrollbar(handle)
                .into_any_element()
        } else {
            menu.into_any_element()
        }
    }
}

type HoverCb = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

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
    checked: bool,
    submenu: Option<bool>,
    disabled: bool,
    palette: Palette,
    on_click: Option<UiCb>,
    on_hover: Option<HoverCb>,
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
            checked: false,
            submenu: None,
            disabled: false,
            palette,
            on_click: None,
            on_hover: None,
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

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn submenu(mut self, opens_left: bool) -> Self {
        self.submenu = Some(opens_left);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    pub fn on_hover(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for UiMenuRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fp = self.palette.floating();
        let cb = self.on_click;
        let hover_cb = self.on_hover;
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
            fp.text_on_tint(fp.danger)
        } else if self.active {
            fp.text_on_tint(fp.accent)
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
            .when(self.disabled, |d| d.opacity(0.45))
            .when(!self.disabled, |d| {
                d.cursor_pointer()
                    .when(self.active, |d| {
                        d.bg(if self.danger { hover_bg } else { active_bg })
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(pressed_bg))
            });

        if !self.disabled
            && let Some(cb) = cb
        {
            row = row.on_click(move |_, w, cx| cb(w, cx));
        }
        if let Some(hover_cb) = hover_cb {
            row = row.on_hover(move |hovered, w, cx| hover_cb(hovered, w, cx));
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
        if self.shortcut.is_some() || self.checked || self.submenu.is_some() {
            let mut right = div().flex_shrink_0().flex().items_center().gap(px(6.0));
            if let Some(sc) = self.shortcut {
                right = right.child(
                    div()
                        .text_size(px((ui_sz - 1.).max(12.)))
                        .text_color(Palette::hsla(fp.quiet_text()))
                        .child(sc),
                );
            }
            if self.checked {
                right = right.child(
                    crate::desktop::assets::icon("check")
                        .with_size(px(13.0))
                        .text_color(Palette::hsla(fp.accent)),
                );
            } else if let Some(opens_left) = self.submenu {
                right = right.child(
                    crate::desktop::assets::icon(if opens_left {
                        "chevron-left"
                    } else {
                        "chevron-right"
                    })
                    .with_size(px(13.0))
                    .text_color(Palette::hsla(fp.muted)),
                );
            }
            row = row.child(right);
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_skips_separators_wraps_and_does_not_keep_actions_alive() {
        let nav = MenuNavigation::default();
        let action: UiCb = Rc::new(|_, _| {});
        nav.actions.borrow_mut().extend([
            (0, false, Rc::downgrade(&action)),
            (3, true, Rc::downgrade(&action)),
        ]);
        nav.move_selection(true);
        assert_eq!(nav.selected.get(), Some(0));
        assert!(nav.action(true).is_none());
        nav.move_selection(false);
        assert_eq!(nav.selected.get(), Some(3));
        assert!(nav.action(true).is_some());
        drop(action);
        assert!(nav.action(false).is_none());
        nav.reset();
        nav.move_selection(true);
        assert!(nav.selected.get().is_none());
    }
}
