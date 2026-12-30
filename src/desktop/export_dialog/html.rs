//! The theme picker and all HTML outputs resolve the same light/dark palette.
use super::{ExportDialogState, HtmlActionCb, HtmlExportAction};
use crate::desktop::assets::icon;
use crate::desktop::theme::{Palette, RADIUS_MD, THEME_FAMILIES, mix_rgb};
use crate::desktop::ui::{BoolCb, UiSwitch};
use crate::export::ExportPalette;
use crate::i18n::{UiLanguage, tr, tr_count};
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px, rgb};

impl ExportDialogState {
    /// Return a short toast for background jobs and keep one actionable
    /// detail in the dialog. Do not mix a preview with the last file's log.
    pub(crate) fn html_warnings(
        &mut self,
        lang: UiLanguage,
        browser: bool,
        warnings: &[String],
    ) -> Option<String> {
        self.html_notice = None;
        let first = warnings.first()?;
        let key = if browser {
            "export.browser_warnings"
        } else {
            "export.copy_warnings"
        };
        let summary = tr_count(lang, key, warnings.len());
        let mut detail = first.chars().take(160).collect::<String>();
        if detail.len() < first.len() {
            detail.push('…');
        }
        self.html_notice = Some(format!("{summary}\n{detail}"));
        Some(summary)
    }
}

pub(crate) struct HtmlTheme {
    pub palette: Palette,
    pub plain_print: bool,
}

impl HtmlTheme {
    pub(crate) fn resolve(editor: Palette, theme_id: Option<&str>, light: bool) -> Self {
        let selected = THEME_FAMILIES.iter().find(|f| Some(f.id) == theme_id);
        // A chosen theme keeps its accent in light mode. Following the editor
        // with light printing enabled preserves the original white print option.
        let palette = match selected {
            Some(family) if editor.dark && !light => family.dark,
            Some(family) => family.light,
            None if light => THEME_FAMILIES[0].light,
            None => editor,
        };
        Self {
            palette,
            plain_print: light && selected.is_none(),
        }
    }

    fn sample(&self) -> ExportPalette {
        if self.plain_print {
            ExportPalette::default()
        } else {
            self.palette.to_export()
        }
    }
}

pub(super) fn options(
    state: &ExportDialogState,
    lang: UiLanguage,
    palette: Palette,
    on_action: HtmlActionCb,
    on_inline: BoolCb,
    on_light: BoolCb,
) -> impl IntoElement {
    let mut swatches = div().flex().w_full().gap(px(6.0));
    let follow = tr(lang, "export.html_follow");
    let choices = std::iter::once((None, follow.as_str())).chain(THEME_FAMILIES.iter().map(|f| {
        (
            Some(f.id),
            if lang.is_english() {
                f.name_en
            } else {
                f.name_zh
            },
        )
    }));
    for (i, (id, label)) in choices.enumerate() {
        let selected = state.html_theme_id.as_deref() == id;
        let colors = HtmlTheme::resolve(palette, id, state.html_light_print).sample();
        // Match the reader's link contrast, including the white print palette.
        let link = mix_rgb(colors.accent, colors.ink, 0.22);
        let accessible_name = match (selected, lang.is_english()) {
            (true, true) => format!("{label}, selected"),
            (true, false) => format!("{label}，已选中"),
            _ => label.to_owned(),
        };
        let on_pick = on_action.clone();
        swatches = swatches.child(
            Button::new(("exp-html-theme", i))
                .ghost()
                .flex_1()
                .min_w_0()
                .h(px(60.0))
                .p(px(0.0))
                .rounded(px(RADIUS_MD))
                .accessibility_label(accessible_name)
                .cursor_pointer()
                .on_click(move |_, w, cx| {
                    on_pick(HtmlExportAction::SetTheme(id.map(str::to_owned)), w, cx)
                })
                // Keep the sample independent of the button's hover and press fills.
                .child(
                    div()
                        .size_full()
                        .min_w_0()
                        .rounded(px(RADIUS_MD))
                        .bg(rgb(colors.paper))
                        .border(px(if selected { 2.0 } else { 1.0 }))
                        .border_color(if selected {
                            rgb(colors.accent).into()
                        } else {
                            palette.hairline_border()
                        })
                        .hover(move |card| card.border_color(rgb(colors.accent)))
                        .px(px(7.0))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(17.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(link))
                                .child("Aa")
                                .when(selected, |row| row.child(icon("check").with_size(px(14.0)))),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgb(colors.ink))
                                .truncate()
                                .child(label.to_owned()),
                        ),
                ),
        );
    }
    // Only a single tab has a durable folder for linked images.
    let merged = state.source_id.is_none();
    let hint = if merged {
        "export.merged_hint"
    } else if state.inline_html_images {
        "export.inline_hint"
    } else {
        "export.linked_hint"
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.muted))
                .child(tr(lang, "export.html_theme"))
                .child(
                    UiSwitch::new("exp-html-light", state.html_light_print)
                        .label(tr(lang, "export.light_print"))
                        .on_toggle(move |v, w, cx| on_light(v, w, cx)),
                ),
        )
        .child(swatches)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .pt(px(6.0))
                .gap(px(20.0))
                .when(!merged, |row| {
                    row.child(
                        UiSwitch::new("exp-html-inline", state.inline_html_images)
                            .label(tr(lang, "export.inline_images"))
                            .on_toggle(move |v, w, cx| on_inline(v, w, cx)),
                    )
                })
                .child(
                    UiSwitch::new("exp-html-toc", state.html_show_toc)
                        .label(tr(lang, "export.html_toc"))
                        .on_toggle(move |v, w, cx| {
                            on_action(HtmlExportAction::ToggleToc(v), w, cx)
                        }),
                ),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(palette.muted))
                .child(tr(lang, hint)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_diagnostics_expire_without_overwriting_saved_file_logs() {
        let mut state = ExportDialogState {
            logs: vec!["saved.html".into()],
            ..Default::default()
        };
        let warnings = ["图片".repeat(200), "More".into()];
        let summary = state
            .html_warnings(UiLanguage::ZhCn, true, &warnings)
            .unwrap();
        assert!(summary.contains("2 条提醒"));
        let detail = state.html_notice.as_deref().unwrap();
        assert!(detail.ends_with("图片…"));
        assert!(!detail.contains("More"));
        let copied = state
            .html_warnings(UiLanguage::En, false, &warnings)
            .unwrap();
        assert!(copied.contains("HTML copied") && copied.contains('2'));
        assert!(state.html_warnings(UiLanguage::En, false, &[]).is_none());
        assert!(state.html_notice.is_none());
        assert_eq!(state.logs, ["saved.html"]);
    }

    #[test]
    fn swatches_follow_editor_brightness_and_keep_explicit_light_themes() {
        let paper = &THEME_FAMILIES[0];
        for family in THEME_FAMILIES {
            let resolve = |editor, light| HtmlTheme::resolve(editor, Some(family.id), light);
            assert_eq!(
                resolve(paper.light, false).sample(),
                family.light.to_export()
            );
            assert_eq!(resolve(paper.dark, false).sample(), family.dark.to_export());
            assert_eq!(resolve(paper.dark, true).sample(), family.light.to_export());
            assert_eq!(
                HtmlTheme::resolve(family.dark, None, false).sample(),
                family.dark.to_export()
            );
        }
        assert_eq!(
            HtmlTheme::resolve(paper.dark, None, true).sample(),
            ExportPalette::default()
        );
    }
}
