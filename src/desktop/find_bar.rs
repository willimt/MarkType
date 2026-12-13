//! Floating Find & Replace bar over canonical Markdown source.

use crate::desktop::theme::Palette;
use crate::desktop::ui::{
    ButtonScale, ButtonTone, FeedbackTone, UiButton, UiCb, UiInlineNotice, UiTextField,
};
use crate::i18n::{UiLanguage, tr};
use crate::search::SearchOptions;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{Entity, InteractiveElement, IntoElement, ParentElement, Styled, div, px};
use std::ops::Range;

#[derive(Default)]
pub(crate) struct FindState {
    pub open: bool,
    pub show_replace: bool,
    pub query: String,
    pub replacement: String,
    pub options: SearchOptions,
    pub scope: Option<(u64, bool, Range<usize>)>,
    pub matches: Vec<Range<usize>>,
    pub active_match: Option<usize>,
    pub regex_error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_find_bar(
    state: &FindState,
    lang: UiLanguage,
    palette: Palette,
    read_only: bool,
    query_input: &Entity<InputState>,
    replace_input: &Entity<InputState>,
    on_toggle_case: UiCb,
    on_toggle_word: UiCb,
    on_toggle_regex: UiCb,
    on_toggle_scope: UiCb,
    on_prev: UiCb,
    on_next: UiCb,
    on_replace_one: UiCb,
    on_replace_all: UiCb,
    on_close: UiCb,
) -> impl IntoElement {
    let count_text = if state.query.is_empty() {
        String::new()
    } else if state.matches.is_empty() {
        "0 / 0".to_owned()
    } else {
        let cur = state.active_match.map_or(1, |i| i + 1);
        format!("{cur} / {}", state.matches.len())
    };

    div()
        .id("find-bar")
        .occlude()
        .w(px(480.0))
        .p(px(12.0))
        .rounded(px(12.0))
        .bg(Palette::hsla(palette.paper))
        .border_1()
        .border_color(Palette::hsla(palette.border))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
            cx.stop_propagation()
        })
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(div().flex_1().child(UiTextField::new(query_input).small()))
                .child(
                    div()
                        .min_w(px(52.0))
                        .text_size(px(13.0))
                        .text_color(Palette::hsla(palette.muted))
                        .child(count_text),
                )
                .child(
                    UiButton::new("find-case", "Aa", palette)
                        .scale(ButtonScale::Sm)
                        .tone(if state.options.case_sensitive {
                            ButtonTone::Primary
                        } else {
                            ButtonTone::Ghost
                        })
                        .on_click(move |_, w, cx| on_toggle_case(w, cx)),
                )
                .child(
                    UiButton::new("find-word", "W", palette)
                        .scale(ButtonScale::Sm)
                        .tone(if state.options.whole_word {
                            ButtonTone::Primary
                        } else {
                            ButtonTone::Ghost
                        })
                        .on_click(move |_, w, cx| on_toggle_word(w, cx)),
                )
                .child(
                    UiButton::new("find-regex", ".*", palette)
                        .scale(ButtonScale::Sm)
                        .tone(if state.options.regex {
                            ButtonTone::Primary
                        } else {
                            ButtonTone::Ghost
                        })
                        .on_click(move |_, w, cx| on_toggle_regex(w, cx)),
                )
                .child(
                    UiButton::new("find-scope", tr(lang, "find.selection_scope"), palette)
                        .scale(ButtonScale::Sm)
                        .tone(if state.scope.is_some() {
                            ButtonTone::Primary
                        } else {
                            ButtonTone::Ghost
                        })
                        .on_click(move |_, w, cx| on_toggle_scope(w, cx)),
                )
                .child(
                    UiButton::new("find-prev", "", palette)
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Ghost)
                        .icon(IconName::ArrowUp)
                        .on_click(move |_, w, cx| on_prev(w, cx)),
                )
                .child(
                    UiButton::new("find-next", "", palette)
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Ghost)
                        .icon(IconName::ArrowDown)
                        .on_click(move |_, w, cx| on_next(w, cx)),
                )
                .child(
                    UiButton::new("find-close", "", palette)
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Ghost)
                        .icon(IconName::X)
                        .on_click(move |_, w, cx| on_close(w, cx)),
                ),
        )
        .when(state.show_replace && !read_only, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .child(UiTextField::new(replace_input).small()),
                    )
                    .child(
                        UiButton::new("find-rep-one", tr(lang, "find.replace"), palette)
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Secondary)
                            .disabled(state.matches.is_empty())
                            .on_click(move |_, w, cx| on_replace_one(w, cx)),
                    )
                    .child(
                        UiButton::new("find-rep-all", tr(lang, "find.replace_all"), palette)
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Secondary)
                            .disabled(state.matches.is_empty())
                            .on_click(move |_, w, cx| on_replace_all(w, cx)),
                    ),
            )
        })
        .when_some(state.regex_error.as_ref(), |d, err| {
            d.child(UiInlineNotice::new(
                FeedbackTone::Error,
                err.clone(),
                palette,
            ))
        })
}
