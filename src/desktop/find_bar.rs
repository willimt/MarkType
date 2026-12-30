//! Find & Replace over the current source or visual document.

use crate::desktop::theme::{Palette, RADIUS_XL};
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
    /// Tab id, canvas kind and document revision used to compute the ranges.
    pub match_version: Option<(usize, bool, u64)>,
    pub matches: std::sync::Arc<Vec<Range<usize>>>,
    pub pending: Option<std::sync::Arc<()>>,
    pub reveal_when_ready: bool,
    pub step_when_ready: Option<bool>,
    pub active_match: Option<usize>,
    pub regex_error: Option<String>,
}

impl FindState {
    pub fn clear_results(&mut self) {
        self.pending = None;
        self.reveal_when_ready = false;
        self.step_when_ready = None;
        self.matches = Default::default();
        self.active_match = None;
        self.match_version = None;
        self.regex_error = None;
    }

    /// Replacements are entirely inside the scope. The unchanged suffix has
    /// the same length in source bytes or in visual document positions.
    pub fn after_replace(&mut self, before: usize, after: usize, revision: u64) {
        if let Some((rev, _, range)) = &mut self.scope {
            let Some(end) = before
                .checked_sub(range.end)
                .and_then(|suffix| after.checked_sub(suffix))
            else {
                return; // Keep the stale revision so the search fails closed.
            };
            if end >= range.start {
                range.end = end;
                *rev = revision;
            }
        }
    }

    pub fn stale_scope(&self, prose: bool, revision: u64, extent: usize) -> bool {
        self.scope.as_ref().is_some_and(|(rev, visual, range)| {
            *visual != prose || *rev != revision || range.end > extent
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_find_bar(
    state: &FindState,
    lang: UiLanguage,
    palette: Palette,
    read_only: bool,
    query_input: &Entity<InputState>,
    replace_input: &Entity<InputState>,
    on_toggle_replace: UiCb,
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
    } else if state.pending.is_some() {
        "…".to_owned()
    } else if state.matches.is_empty() {
        "0 / 0".to_owned()
    } else {
        let cur = state.active_match.map_or(1, |i| i + 1);
        format!("{cur} / {}", state.matches.len())
    };

    let fp = palette.floating();
    div()
        .id("find-bar")
        .occlude()
        .w_full()
        .max_w(px(620.0))
        .p(px(9.0))
        .rounded(px(RADIUS_XL))
        .bg(Palette::hsla(fp.paper))
        .border_1()
        .border_color(palette.floating_border())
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
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                // Wrap whole groups so Previous, Next and Close stay together.
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w(px(258.))
                        .items_center()
                        .gap(px(3.))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(UiTextField::new(query_input).small().search()),
                        )
                        .child(
                            div()
                                .min_w(px(42.))
                                .mx(px(4.))
                                .text_size(px(13.0))
                                .text_color(Palette::hsla(palette.muted))
                                .child(count_text),
                        )
                        .child(
                            UiButton::new("find-prev", "", palette)
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .icon(IconName::ArrowUp)
                                .tooltip(format!("{} (Shift+F3)", tr(lang, "find.prev")))
                                .on_click(move |_, w, cx| on_prev(w, cx)),
                        )
                        .child(
                            UiButton::new("find-next", "", palette)
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .icon(IconName::ArrowDown)
                                .tooltip(format!("{} (F3)", tr(lang, "find.next")))
                                .on_click(move |_, w, cx| on_next(w, cx)),
                        )
                        .child(
                            UiButton::new("find-close", "", palette)
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .icon(IconName::X)
                                .tooltip(format!("{} (Esc)", tr(lang, "dialogs.close")))
                                .on_click(move |_, w, cx| on_close(w, cx)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(3.))
                        .when(!read_only, |row| {
                            row.child(
                                UiButton::new(
                                    "find-toggle-replace",
                                    tr(lang, "find.replace"),
                                    palette,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .tooltip(tr(lang, "find.toggle_replace_tip"))
                                .icon(if state.show_replace {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .on_click(move |_, w, cx| on_toggle_replace(w, cx)),
                            )
                        })
                        .child(
                            UiButton::new("find-case", "Aa", palette)
                                .scale(ButtonScale::Sm)
                                .tone(if state.options.case_sensitive {
                                    ButtonTone::Primary
                                } else {
                                    ButtonTone::Ghost
                                })
                                .tooltip(tr(lang, "find.case_sensitive"))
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
                                .tooltip(tr(lang, "find.whole_word"))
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
                                .tooltip(tr(lang, "find.regex"))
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
                                .tooltip(tr(lang, "find.selection_scope"))
                                .on_click(move |_, w, cx| on_toggle_scope(w, cx)),
                        ),
                ),
        )
        .when(state.show_replace && read_only, |d| {
            d.child(UiInlineNotice::new(
                FeedbackTone::Info,
                tr(lang, "find.read_only"),
                palette,
            ))
        })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{compile_pattern, find_matches, replace_scoped_text};

    #[test]
    fn changing_query_cancels_previous_worker_and_discards_queued_navigation() {
        let mut state = FindState {
            pending: Some(std::sync::Arc::new(())),
            match_version: Some((7, true, 1)),
            reveal_when_ready: true,
            step_when_ready: Some(false),
            ..Default::default()
        };
        let worker = std::sync::Arc::downgrade(state.pending.as_ref().unwrap());
        state.clear_results();
        assert!(worker.upgrade().is_none());
        assert_eq!(state.match_version, None);
        assert!(!state.reveal_when_ready);
        assert_eq!(state.step_when_ready, None);
    }

    #[test]
    fn replacing_one_then_all_never_touches_the_suffix() {
        let original = "foo\r\nfoo foo";
        for replacement in ["1", "", "中文🙂"] {
            let mut state = FindState {
                scope: Some((1, false, 0..8)),
                ..Default::default()
            };
            let edited = original.replacen("foo", replacement, 1);
            state.after_replace(original.len(), edited.len(), 2);
            let range = &state.scope.as_ref().unwrap().2;
            assert!(!state.stale_scope(false, 2, edited.len()));
            assert_eq!(
                find_matches(&edited, "foo", Default::default(), Some(range))
                    .matches
                    .len(),
                1
            );
            let regex = compile_pattern(
                "(foo)",
                SearchOptions {
                    regex: true,
                    ..Default::default()
                },
            )
            .unwrap();
            let (out, _, count) =
                replace_scoped_text(&edited, &regex, "[$1]", true, Some(range)).unwrap();
            assert_eq!(count, 1);
            assert_eq!(out, format!("{replacement}\r\n[foo] foo"));
            state.after_replace(edited.len(), out.len(), 3);
            assert_eq!(&out[state.scope.unwrap().2.end..], " foo");
        }
    }

    #[test]
    fn visual_scope_survives_deletion_but_not_unknown_changes() {
        let mut state = FindState {
            scope: Some((1, true, 2..5)),
            ..Default::default()
        };
        state.after_replace(9, 6, 2);
        assert_eq!(state.scope, Some((2, true, 2..2)));
        assert!(state.stale_scope(false, 2, 6));
        assert!(state.stale_scope(true, 3, 6));
        assert!(!state.stale_scope(true, 2, 6));
    }
}
