//! Unified Publishing Export dialog (Typst PDF & Standalone HTML5).

use crate::desktop::theme::{Palette, THEME_FAMILIES};
use crate::desktop::ui::{
    BoolCb, ButtonScale, ButtonTone, FeedbackTone, PathCb, UiButton, UiCb, UiDialog,
    UiInlineNotice, UiSegmented, UiSwitch, UiTextField,
};
use crate::export::typst::frontmatter::{DocumentMetadata, FrontmatterData};
use crate::export::typst::runner::TypstAvailability;
use crate::export::typst::templates::TemplateConfig;
use crate::i18n::{UiLanguage, tr};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use std::path::PathBuf;
use std::rc::Rc;

pub(crate) mod gallery;
mod layout;
pub(crate) mod pdf_preview;
use layout::{LayoutCb, layout_controls};
use pdf_preview::{PreviewAction, PreviewCb, PreviewState};

pub(crate) type ExportFormatCb = Rc<dyn Fn(ExportFormat, &mut Window, &mut App)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HtmlExportAction {
    ToggleToc(bool),
    SetTheme(Option<String>),
    PreviewBrowser,
    CopyHtml,
}

pub(crate) type HtmlActionCb = Rc<dyn Fn(HtmlExportAction, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    #[default]
    TypstPdf,
    Html,
}

/// Choices explicitly set in frontmatter or edited during this export survive
/// template switches. Only unset values follow the active template.
#[derive(Default)]
pub(crate) struct TemplateChoices {
    pub cover: Option<bool>,
    pub toc: Option<bool>,
    pub depth: Option<u8>,
    pub shift: Option<bool>,
}

impl TemplateChoices {
    pub fn for_doc(fm: &FrontmatterData, cover: bool, toc: bool) -> Self {
        Self {
            cover: fm.show_cover.or((!cover).then_some(false)),
            toc: fm.show_toc.or((!toc).then_some(false)),
            depth: fm.toc_depth,
            shift: fm.shift_headings,
        }
    }
}

pub(crate) struct ExportDialogState {
    pub source_id: Option<usize>,
    pub source_label: String,
    pub format: ExportFormat,
    pub template_id: String,
    pub template_path: Option<PathBuf>,
    pub templates: Vec<TemplateConfig>,
    pub template_issues: Vec<String>,
    pub gallery: Option<gallery::Gallery>,
    pub metadata: DocumentMetadata,
    pub choices: TemplateChoices,
    pub inline_html_images: bool,
    pub html_show_toc: bool,
    pub html_theme_id: Option<String>,
    pub light_print: bool,
    pub html_light_print: bool,
    pub expanded: bool,
    pub running: bool,
    // A failed validation belongs to this form, never to the last export result.
    form_error: Option<(ExportFormat, String)>,
    pub previous_source: Option<String>,
    pub logs: Vec<String>,
    pub warning: Option<String>,
    pub error: Option<String>,
    pub last_output: Option<PathBuf>,
    pub typst_status: TypstAvailability,
    pub preview: Option<PreviewState>,
}

impl Default for ExportDialogState {
    fn default() -> Self {
        Self {
            source_id: None,
            source_label: String::new(),
            format: ExportFormat::TypstPdf,
            template_id: "tech-doc".into(),
            template_path: None,
            templates: Vec::new(),
            template_issues: Vec::new(),
            gallery: None,
            metadata: DocumentMetadata::default(),
            choices: TemplateChoices::default(),
            inline_html_images: true,
            html_show_toc: true,
            html_theme_id: None,
            light_print: false,
            html_light_print: false,
            expanded: false,
            running: false,
            form_error: None,
            previous_source: None,
            logs: Vec::new(),
            warning: None,
            error: None,
            last_output: None,
            typst_status: TypstAvailability::Checking,
            preview: None,
        }
    }
}

impl ExportDialogState {
    pub fn prepare_form(&mut self) {
        self.form_error = None;
        if self.previous_source.is_none() && (self.last_output.is_some() || self.error.is_some()) {
            self.previous_source = Some(self.source_label.clone());
        }
    }

    pub fn set_form_error(&mut self, message: String) {
        self.form_error = Some((self.format, message));
    }

    fn current_form_error(&self) -> Option<&str> {
        self.form_error
            .as_ref()
            .filter(|(format, _)| *format == self.format)
            .map(|(_, message)| message.as_str())
    }

    pub fn validate_form(&mut self, margin: &str, lang: UiLanguage) -> bool {
        use crate::export::typst::frontmatter::PageMargin;

        self.form_error = None;
        if self.format == ExportFormat::TypstPdf {
            self.metadata.margin = if margin.trim().is_empty() {
                None
            } else if let Some(value) = PageMargin::parse_shorthand(margin) {
                Some(value)
            } else {
                self.expanded = true;
                self.set_form_error(tr(lang, "export.margin_error"));
                return false;
            };
        }
        true
    }

    pub fn selected_template(&self) -> Option<&TemplateConfig> {
        self.templates
            .iter()
            .find(|t| t.id == self.template_id && t.source_path == self.template_path)
    }

    pub fn apply_template_defaults(&mut self) {
        let Some(tpl) = self.selected_template() else {
            return;
        };
        let defaults = tpl.defaults.clone();
        let m = &mut self.metadata;
        m.show_cover = self.choices.cover.unwrap_or(defaults.show_cover);
        m.show_toc = self.choices.toc.unwrap_or(defaults.show_toc);
        m.toc_depth = self.choices.depth.unwrap_or(defaults.toc_depth.clamp(1, 5));
        m.shift_headings = self.choices.shift.unwrap_or(defaults.shift_headings);
        self.light_print = m.print_friendly.unwrap_or(defaults.print_friendly);
        // Leave chapter_break as None for an automatic, template-specific choice.
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_export_dialog(
    state: &ExportDialogState,
    window: &Window,
    lang: UiLanguage,
    palette: Palette,
    title_input: &Entity<InputState>,
    subtitle_input: &Entity<InputState>,
    author_input: &Entity<InputState>,
    date_input: &Entity<InputState>,
    margin_input: &Entity<InputState>,
    document_id_input: &Entity<InputState>,
    on_format: ExportFormatCb,
    on_gallery: gallery::GalleryCb,
    on_toggle_cover: BoolCb,
    on_toggle_toc: BoolCb,
    on_set_toc_depth: crate::desktop::ui::UsizeCb,
    on_toggle_shift: BoolCb,
    on_toggle_inline_imgs: BoolCb,
    on_toggle_light_print: BoolCb,
    on_html_action: HtmlActionCb,
    on_layout: LayoutCb,
    on_export: BoolCb,
    on_preview: PreviewCb,
    on_open_output: PathCb,
    on_reveal_output: PathCb,
    on_browse_typst: UiCb,
    on_redetect_typst: UiCb,
    on_close: UiCb,
) -> impl IntoElement {
    if let Some(preview) = &state.preview {
        return preview.dialog(
            lang,
            palette,
            on_preview,
            state.gallery.is_none().then_some(on_export),
        );
    }
    if let Some(gallery) = &state.gallery {
        return gallery.dialog(state, lang, palette, window, on_gallery);
    }
    let english = lang.is_english();
    let f1 = on_format.clone();
    let f2 = on_format;
    let c1 = on_close.clone();

    let mut dlg = UiDialog::new("export-dialog", tr(lang, "export.title"), palette)
        .width(if state.format == ExportFormat::TypstPdf {
            760.0
        } else {
            660.0
        })
        .on_dismiss(move |w, cx| c1(w, cx))
        .child(
            div()
                .text_size(px(13.0))
                .text_color(Palette::hsla(palette.muted))
                .child(state.source_label.clone()),
        );
    if state.running {
        return dlg
            .child(UiInlineNotice::new(
                FeedbackTone::Info,
                format!("{}\n{}", tr(lang, "export.running"), state.logs.join("\n")),
                palette,
            ))
            .footer_action(
                UiButton::new("exp-background", tr(lang, "export.background"), palette)
                    .tone(ButtonTone::Secondary)
                    .on_click(move |_, w, cx| on_close(w, cx)),
            );
    }
    if let Some(message) = state.current_form_error() {
        dlg = dlg.child(UiInlineNotice::new(
            FeedbackTone::Error,
            message.to_owned(),
            palette,
        ));
    }
    let with_notice = |mut dialog: UiDialog| {
        if let Some(err) = &state.error {
            dialog = dialog.child(UiInlineNotice::new(
                FeedbackTone::Error,
                err.clone(),
                palette,
            ));
        }
        if let Some(warning) = &state.warning {
            dialog = dialog.child(UiInlineNotice::new(
                FeedbackTone::Warning,
                warning.clone(),
                palette,
            ));
        }
        dialog
    };
    if state.previous_source.is_none() {
        dlg = with_notice(dlg);
    }
    dlg = dlg.child(
        div().flex().items_center().justify_between().child(
            UiSegmented::new("export-fmt-seg", palette)
                .item(
                    tr(lang, "export.format_typst"),
                    state.format == ExportFormat::TypstPdf,
                    move |w, cx| f1(ExportFormat::TypstPdf, w, cx),
                )
                .item(
                    tr(lang, "export.format_html"),
                    state.format == ExportFormat::Html,
                    move |w, cx| f2(ExportFormat::Html, w, cx),
                ),
        ),
    );

    if state.format == ExportFormat::TypstPdf {
        // Typst availability notice
        match &state.typst_status {
            TypstAvailability::Checking => {
                dlg = dlg.child(UiInlineNotice::new(
                    FeedbackTone::Info,
                    tr(lang, "export.typst_checking"),
                    palette,
                ));
            }
            TypstAvailability::Found { version, .. } => {
                let msg = tr(lang, "export.typst_ready").replace("%{version}", version);
                dlg = dlg.child(UiInlineNotice::new(FeedbackTone::Info, msg, palette));
            }
            TypstAvailability::Missing => {
                let browse_cb = on_browse_typst.clone();
                let redetect_cb = on_redetect_typst.clone();
                dlg = dlg
                    .child(UiInlineNotice::new(
                        FeedbackTone::Warning,
                        tr(lang, "export.typst_missing"),
                        palette,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                UiButton::new(
                                    "exp-typst-browse",
                                    tr(lang, "export.typst_browse"),
                                    palette,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Secondary)
                                .icon(IconName::FolderOpen)
                                .on_click(move |_, w, cx| browse_cb(w, cx)),
                            )
                            .child(
                                UiButton::new(
                                    "exp-typst-redetect",
                                    tr(lang, "export.typst_redetect"),
                                    palette,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .editor_icon("refresh")
                                .on_click(move |_, w, cx| redetect_cb(w, cx)),
                            )
                            .child(
                                UiButton::new(
                                    "exp-typst-download",
                                    tr(lang, "export.typst_download"),
                                    palette,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Ghost)
                                .icon(IconName::ExternalLink)
                                .on_click(move |_, _, cx| cx.open_url("https://typst.app/")),
                            ),
                    );
            }
        }

        dlg = dlg.child(gallery::template_picker(state, lang, palette, on_gallery));

        let compact = state.metadata.compact == Some(true)
            && state
                .selected_template()
                .is_some_and(|t| t.layout_family().is_some());
        // Metadata fields
        dlg = dlg
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(px(8.0))
                    .child(labeled_field(
                        tr(lang, "export.doc_title"),
                        title_input,
                        palette,
                    ))
                    .child(labeled_field(
                        tr(lang, "export.doc_subtitle"),
                        subtitle_input,
                        palette,
                    ))
                    .child(labeled_field(
                        tr(lang, "export.doc_author"),
                        author_input,
                        palette,
                    ))
                    .child(labeled_field(
                        tr(lang, "export.doc_date"),
                        date_input,
                        palette,
                    )),
            )
            .child({
                let depth_val = state.metadata.toc_depth.clamp(1, 5) as usize;
                let depth_dec = on_set_toc_depth.clone();
                let depth_inc = on_set_toc_depth;
                let row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.0))
                    .pt(px(2.0));
                let row = if compact {
                    row.child(
                        div()
                            .text_size(px(13.0))
                            .text_color(Palette::hsla(palette.muted))
                            .child(tr(lang, "export.compact_hint")),
                    )
                } else {
                    row.child(
                        UiSwitch::new("exp-cover", state.metadata.show_cover)
                            .label(tr(lang, "export.show_cover"))
                            .on_toggle(move |v, w, cx| on_toggle_cover(v, w, cx)),
                    )
                    .child(
                        UiSwitch::new("exp-toc", state.metadata.show_toc)
                            .label(tr(lang, "export.show_toc"))
                            .on_toggle(move |v, w, cx| on_toggle_toc(v, w, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .text_color(Palette::hsla(palette.muted))
                                    .child(tr(lang, "export.toc_depth")),
                            )
                            .child(
                                UiButton::new("exp-depth-dec", "−", palette)
                                    .scale(ButtonScale::Sm)
                                    .tone(ButtonTone::Ghost)
                                    .disabled(!state.metadata.show_toc || depth_val <= 1)
                                    .on_click(move |_, w, cx| {
                                        depth_dec(depth_val.saturating_sub(1).max(1), w, cx);
                                    }),
                            )
                            .child(
                                div()
                                    .min_w(px(18.0))
                                    .text_center()
                                    .text_size(px(13.5))
                                    .text_color(Palette::hsla(palette.ink))
                                    .child(depth_val.to_string()),
                            )
                            .child(
                                UiButton::new("exp-depth-inc", "+", palette)
                                    .scale(ButtonScale::Sm)
                                    .tone(ButtonTone::Ghost)
                                    .disabled(!state.metadata.show_toc || depth_val >= 5)
                                    .on_click(move |_, w, cx| {
                                        depth_inc((depth_val + 1).min(5), w, cx);
                                    }),
                            ),
                    )
                };
                row.child(
                    UiSwitch::new("exp-shift", state.metadata.shift_headings)
                        .label(tr(lang, "export.shift_headings"))
                        .on_toggle(move |v, w, cx| on_toggle_shift(v, w, cx)),
                )
            })
            .child(layout_controls(
                state,
                lang,
                palette,
                margin_input,
                document_id_input,
                on_layout,
            ));
    } else {
        let on_toc = on_html_action.clone();
        let on_theme_follow = on_html_action.clone();
        let follow_tone = if state.html_theme_id.is_none() {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        };
        let mut theme_pills = div().flex().flex_wrap().items_center().gap(px(6.0)).child(
            UiButton::new(
                "exp-html-theme-follow",
                if english {
                    "Follow Editor"
                } else {
                    "跟随编辑器"
                },
                palette,
            )
            .scale(ButtonScale::Sm)
            .tone(follow_tone)
            .on_click(move |_, w, cx| on_theme_follow(HtmlExportAction::SetTheme(None), w, cx)),
        );
        for (idx, family) in THEME_FAMILIES.iter().enumerate() {
            let selected = state.html_theme_id.as_deref() == Some(family.id);
            let on_pick = on_html_action.clone();
            let id = family.id;
            let name = if english {
                family.name_en
            } else {
                family.name_zh
            };
            theme_pills = theme_pills.child(
                UiButton::new(("exp-html-theme", idx), name, palette)
                    .scale(ButtonScale::Sm)
                    .tone(if selected {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    })
                    .on_click(move |_, w, cx| {
                        on_pick(HtmlExportAction::SetTheme(Some(id.to_owned())), w, cx);
                    }),
            );
        }
        dlg = dlg
            .child(labeled_field(
                tr(lang, "export.doc_title"),
                title_input,
                palette,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(16.0))
                    .child(
                        UiSwitch::new("exp-html-inline", state.inline_html_images)
                            .label(tr(lang, "export.inline_images"))
                            .on_toggle(move |v, w, cx| on_toggle_inline_imgs(v, w, cx)),
                    )
                    .child(
                        UiSwitch::new("exp-html-light", state.html_light_print)
                            .label(tr(lang, "export.light_print"))
                            .on_toggle(move |v, w, cx| on_toggle_light_print(v, w, cx)),
                    )
                    .child(
                        UiSwitch::new("exp-html-toc", state.html_show_toc)
                            .label(if english {
                                "Include Table of Contents"
                            } else {
                                "包含目录"
                            })
                            .on_toggle(move |v, w, cx| {
                                on_toc(HtmlExportAction::ToggleToc(v), w, cx)
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::hsla(palette.muted))
                            .child(if english {
                                "HTML Theme"
                            } else {
                                "HTML 主题配色"
                            }),
                    )
                    .child(theme_pills),
            );
    }

    if let Some(previous) = &state.previous_source {
        let title = if english {
            "Previous export"
        } else {
            "上次导出"
        };
        dlg = dlg.child(
            div()
                .text_size(px(13.0))
                .text_color(Palette::hsla(palette.muted))
                .child(format!("{title} · {previous}")),
        );
        dlg = with_notice(dlg);
    }
    if !state.logs.is_empty() {
        let log_text = state.logs.join("\n");
        dlg = dlg.child(
            div()
                .id("export-logs")
                .w_full()
                .max_h(px(100.0))
                .overflow_y_scroll()
                .p(px(8.0))
                .rounded(px(6.0))
                .bg(Palette::hsla(palette.surface))
                .border_1()
                .border_color(Palette::hsla(palette.border))
                .font_family("Consolas")
                .text_size(px(12.5))
                .text_color(Palette::hsla(palette.muted))
                .child(log_text),
        );
    }

    if let Some(out) = &state.last_output {
        let p1 = out.clone();
        let p2 = out.clone();
        dlg = dlg.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    UiButton::new("exp-open-out", tr(lang, "export.open_output"), palette)
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Secondary)
                        .icon(IconName::ExternalLink)
                        .on_click(move |_, w, cx| on_open_output(p1.clone(), w, cx)),
                )
                .child(
                    UiButton::new("exp-reveal-out", tr(lang, "export.reveal_folder"), palette)
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Ghost)
                        .icon(IconName::FolderOpen)
                        .on_click(move |_, w, cx| on_reveal_output(p2.clone(), w, cx)),
                ),
        );
    }

    let exp_primary = on_export.clone();
    let exp_typ = on_export;
    let c2 = on_close;

    dlg = dlg.footer_action(
        UiButton::new(
            "exp-cancel",
            tr(
                lang,
                if state.last_output.is_some() {
                    "dialogs.close"
                } else {
                    "dialogs.cancel"
                },
            ),
            palette,
        )
        .tone(ButtonTone::Ghost)
        .on_click(move |_, w, cx| c2(w, cx)),
    );

    if state.format == ExportFormat::TypstPdf {
        dlg = dlg.footer_action(
            UiButton::new("exp-typ-src", tr(lang, "export.export_typ_only"), palette)
                .tone(ButtonTone::Secondary)
                .disabled(state.selected_template().is_none())
                .on_click(move |_, w, cx| exp_typ(true, w, cx)),
        );
    }

    let typst_unavailable = !matches!(state.typst_status, TypstAvailability::Found { .. });
    let pdf_disabled = state.format == ExportFormat::TypstPdf
        && (state.selected_template().is_none() || typst_unavailable);

    if state.format == ExportFormat::TypstPdf {
        let mut preview_btn =
            UiButton::new("exp-preview", tr(lang, "export.preview_open"), palette)
                .tone(ButtonTone::Secondary)
                .disabled(pdf_disabled)
                .on_click(move |_, w, cx| on_preview(PreviewAction::Open, w, cx));
        if pdf_disabled && typst_unavailable {
            preview_btn = preview_btn.tooltip(tr(lang, "export.typst_required_tip"));
        }
        dlg = dlg.footer_action(preview_btn);
    } else {
        let on_copy = on_html_action.clone();
        let on_browser = on_html_action;
        dlg = dlg
            .footer_action(
                UiButton::new(
                    "exp-html-copy",
                    if english { "Copy HTML" } else { "复制 HTML" },
                    palette,
                )
                .tone(ButtonTone::Secondary)
                .disabled(state.running)
                .on_click(move |_, w, cx| on_copy(HtmlExportAction::CopyHtml, w, cx)),
            )
            .footer_action(
                UiButton::new(
                    "exp-html-browser",
                    if english {
                        "Preview in Browser"
                    } else {
                        "浏览器预览"
                    },
                    palette,
                )
                .tone(ButtonTone::Secondary)
                .disabled(state.running)
                .on_click(move |_, w, cx| on_browser(HtmlExportAction::PreviewBrowser, w, cx)),
            );
    }

    let mut export_btn = UiButton::new("exp-run", tr(lang, "export.export_btn"), palette)
        .tone(ButtonTone::Primary)
        .icon(IconName::FileDown)
        .disabled(pdf_disabled)
        .on_click(move |_, w, cx| exp_primary(false, w, cx));
    if pdf_disabled && typst_unavailable {
        export_btn = export_btn.tooltip(tr(lang, "export.typst_required_tip"));
    }
    dlg.footer_action(export_btn)
}

fn labeled_field(label: String, input: &Entity<InputState>, palette: Palette) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(Palette::hsla(palette.muted))
                .child(label),
        )
        .child(UiTextField::new(input))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::typst::{
        default_metadata_for_doc, frontmatter::parse_frontmatter, templates::list_templates,
    };

    #[test]
    fn invalid_margin_on_another_document_keeps_previous_export_attribution() {
        let output = PathBuf::from("A.pdf");
        let mut state = ExportDialogState {
            source_label: "A.md".into(),
            last_output: Some(output.clone()),
            warning: Some("A warning".into()),
            logs: vec!["A log".into()],
            ..Default::default()
        };
        state.prepare_form();
        state.source_label = "B.md".into();
        assert!(!state.validate_form("bad", UiLanguage::En));
        assert!(state.expanded);
        assert!(state.current_form_error().is_some());
        assert!(state.error.is_none());
        assert_eq!(state.previous_source.as_deref(), Some("A.md"));
        state.format = ExportFormat::Html;
        assert!(state.current_form_error().is_none());
        state.format = ExportFormat::TypstPdf;
        assert!(state.validate_form("2cm 3cm", UiLanguage::En));
        assert!(state.current_form_error().is_none());
        assert!(state.metadata.margin.is_some());
        state.set_form_error("Destination already open".into());
        state.prepare_form();
        assert!(state.current_form_error().is_none());
        assert_eq!(state.previous_source.as_deref(), Some("A.md"));
        assert_eq!(state.last_output.as_ref(), Some(&output));
        assert_eq!(state.warning.as_deref(), Some("A warning"));
        assert_eq!(state.logs, ["A log"]);
    }

    #[test]
    fn form_errors_do_not_create_or_overwrite_export_failures() {
        let mut state = ExportDialogState {
            source_label: "A.md".into(),
            ..Default::default()
        };
        assert!(!state.validate_form("3pt invalid", UiLanguage::En));
        state.prepare_form();
        assert!(state.previous_source.is_none());
        state.error = Some("A export failed".into());
        state.prepare_form();
        state.source_label = "B.md".into();
        state.set_form_error("Source closed".into());
        assert!(state.validate_form("", UiLanguage::En));
        assert_eq!(state.previous_source.as_deref(), Some("A.md"));
        assert_eq!(state.error.as_deref(), Some("A export failed"));
        assert!(state.current_form_error().is_none());
    }

    #[test]
    fn switching_templates_keeps_only_explicit_overrides() {
        let md = "---\nshowCover: false\nchapterBreak: false\nprintFriendly: true\n---\n# Demo";
        let mut state = ExportDialogState {
            metadata: default_metadata_for_doc(md, ""),
            choices: TemplateChoices::for_doc(&parse_frontmatter(md), true, true),
            templates: list_templates(None),
            ..Default::default()
        };
        state.apply_template_defaults();
        assert_eq!(state.metadata.toc_depth, 3);
        assert!(state.metadata.show_toc);
        state.template_id = "brief-report".into();
        state.apply_template_defaults();
        assert_eq!(state.metadata.toc_depth, 2);
        assert!(!state.metadata.show_toc);
        state.choices.depth = Some(4);
        state.choices.toc = Some(false);
        state.template_id = "formal-spec".into();
        state.apply_template_defaults();
        assert_eq!(state.metadata.toc_depth, 4);
        assert!(!state.metadata.show_cover && !state.metadata.show_toc);
        assert!(state.light_print);
        assert_eq!(state.metadata.chapter_break, Some(false));
    }
}
