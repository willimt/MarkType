//! Thin semantic UI wrappers over `gpui-kit` components.

pub(crate) mod button;
pub(crate) mod controls;
pub(crate) mod dialog;
pub(crate) mod input;
pub(crate) mod menu;
pub(crate) mod notice;
pub(crate) mod rich_text;

use gpui_kit::{App, Window};
use std::path::PathBuf;
use std::rc::Rc;

pub(crate) type UiCb = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type BoolCb = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub(crate) type UsizeCb = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub(crate) type PathCb = Rc<dyn Fn(PathBuf, &mut Window, &mut App)>;
pub(crate) type ContextPathCb =
    Rc<dyn Fn(PathBuf, bool, bool, gpui_kit::Point<gpui_kit::Pixels>, &mut Window, &mut App)>;
pub(crate) type StringCb = Rc<dyn Fn(String, &mut Window, &mut App)>;

pub(crate) use button::{ButtonScale, ButtonTone, UiButton};
pub(crate) use controls::{UiKbd, UiSegmented, UiStepper, UiSwitch, ui_icon};
pub(crate) use dialog::UiDialog;
pub(crate) use input::UiTextField;
pub(crate) use menu::{UiMenu, UiMenuRow};
pub(crate) use notice::{FeedbackTone, UiInlineNotice, UiToast};
pub(crate) use rich_text::{UiRichText, paint_wrapped_line_range_selection};
