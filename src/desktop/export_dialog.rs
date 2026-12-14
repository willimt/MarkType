//! Unified Publishing Export dialog (Typst PDF & Standalone HTML5).

use crate::desktop::theme::Palette;
use crate::desktop::ui::{
    BoolCb, ButtonScale, ButtonTone, FeedbackTone, PathCb, StringCb, UiButton, UiCb, UiDialog,
    UiInlineNotice, UiSegmented, UiSwitch, UiTextField,
};
use crate::export::typst::frontmatter::DocumentMetadata;
use crate::export::typst::runner::{TypstAvailability, detect_typst};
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

pub(crate) type ExportFormatCb = Rc<dyn Fn(ExportFormat, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ExportFormat {
    #[default]
    TypstPdf,
    Html,
}

pub(crate) struct ExportDialogState {
    pub source_id: Option<usize>,
    pub source_label: String,
    pub format: ExportFormat,
    pub template_id: String,
    pub templates: Vec<TemplateConfig>,
    pub metadata: DocumentMetadata,
    pub inline_html_images: bool,
    pub light_print: bool,
    pub running: bool,
    pub previous_source: Option<String>,
    pub logs: Vec<String>,
    pub warning: Option<String>,
    pub error: Option<String>,
    pub last_output: Option<PathBuf>,
    pub typst_status: TypstAvailability,
}

impl Default for ExportDialogState {
    fn default() -> Self {
        Self {
            source_id: None,
            source_label: String::new(),
            format: ExportFormat::TypstPdf,
            template_id: "tech-doc".into(),
            templates: Vec::new(),
            metadata: DocumentMetadata::default(),
            inline_html_images: true,
            light_print: false,
            running: false,
            previous_source: None,
            logs: Vec::new(),
            warning: None,
            error: None,
            last_output: None,
            typst_status: detect_typst(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_export_dialog(
    state: &ExportDialogState,
    lang: UiLanguage,
    palette: Palette,
    title_input: &Entity<InputState>,
    subtitle_input: &Entity<InputState>,
    author_input: &Entity<InputState>,
    date_input: &Entity<InputState>,
    on_format: ExportFormatCb,
    on_select_template: StringCb,
    on_toggle_cover: BoolCb,
    on_toggle_toc: BoolCb,
    on_set_toc_depth: crate::desktop::ui::UsizeCb,
    on_toggle_shift: BoolCb,
    on_toggle_inline_imgs: BoolCb,
    on_toggle_light_print: BoolCb,
    on_export: BoolCb,
    on_open_output: PathCb,
    on_reveal_output: PathCb,
    on_close: UiCb,
) -> impl IntoElement {
    let english = lang.is_english();
    let f1 = on_format.clone();
    let f2 = on_format;
    let c1 = on_close.clone();

    let mut dlg = UiDialog::new("export-dialog", tr(lang, "export.title"), palette)
        .width(660.0)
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
            TypstAvailability::Found { version, .. } => {
                let msg = tr(lang, "export.typst_ready").replace("%{version}", version);
                dlg = dlg.child(UiInlineNotice::new(FeedbackTone::Info, msg, palette));
            }
            TypstAvailability::Missing => {
                dlg = dlg.child(UiInlineNotice::new(
                    FeedbackTone::Warning,
                    tr(lang, "export.typst_missing"),
                    palette,
                ));
            }
        }

        // Template picker cards (wrap nicely if custom templates are installed)
        let mut tpl_row = div().flex().flex_wrap().gap(px(8.0));
        for (idx, tpl) in state.templates.iter().enumerate() {
            let active = tpl.id == state.template_id;
            let tid = tpl.id.clone();
            let cb = on_select_template.clone();
            tpl_row = tpl_row.child(
                div()
                    .id(("tpl-card", idx))
                    .flex_1()
                    .min_w(px(170.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(Palette::hsla(if active {
                        palette.accent
                    } else {
                        palette.border
                    }))
                    .bg(Palette::hsla(if active {
                        palette.accent_soft
                    } else {
                        palette.surface
                    }))
                    .cursor_pointer()
                    .on_click(move |_, w, cx| cb(tid.clone(), w, cx))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::hsla(palette.ink))
                            .child(tpl.display_name(english).to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(19.0))
                            .text_color(Palette::hsla(palette.muted))
                            .child(tpl.display_description(english).to_owned()),
                    ),
            );
        }
        dlg = dlg.child(tpl_row);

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
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.0))
                    .pt(px(2.0))
                    .child(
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
                    .child(
                        UiSwitch::new("exp-shift", state.metadata.shift_headings)
                            .label(tr(lang, "export.shift_headings"))
                            .on_toggle(move |v, w, cx| on_toggle_shift(v, w, cx)),
                    )
            });
    } else {
        dlg = dlg
            .child(labeled_field(
                tr(lang, "export.doc_title"),
                title_input,
                palette,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(
                        UiSwitch::new("exp-html-inline", state.inline_html_images)
                            .label(tr(lang, "export.inline_images"))
                            .on_toggle(move |v, w, cx| on_toggle_inline_imgs(v, w, cx)),
                    )
                    .child(
                        UiSwitch::new("exp-html-light", state.light_print)
                            .label(tr(lang, "export.light_print"))
                            .on_toggle(move |v, w, cx| on_toggle_light_print(v, w, cx)),
                    ),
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
                .on_click(move |_, w, cx| exp_typ(true, w, cx)),
        );
    }

    let pdf_disabled = state.format == ExportFormat::TypstPdf
        && matches!(state.typst_status, TypstAvailability::Missing);

    dlg.footer_action(
        UiButton::new("exp-run", tr(lang, "export.export_btn"), palette)
            .tone(ButtonTone::Primary)
            .icon(IconName::FileDown)
            .disabled(pdf_disabled)
            .on_click(move |_, w, cx| exp_primary(false, w, cx)),
    )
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
