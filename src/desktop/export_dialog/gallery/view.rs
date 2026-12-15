use super::*;
use crate::i18n::{tr_count, tr_name};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{Div, ObjectFit, StyledImage, img, rgb};

use GalleryAction::*;

fn label(lang: UiLanguage, key: &str) -> String {
    tr(lang, &format!("gallery.{key}"))
}

fn line(content: impl IntoElement, color: u32, size: f32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size * 1.48))
        .text_color(Palette::hsla(color))
        .child(content)
}

fn description(t: &TemplateConfig, lang: UiLanguage) -> String {
    let d = t.display_description(lang.is_english());
    if d.is_empty() {
        label(lang, "no_description")
    } else {
        d.to_owned()
    }
}

fn page_label(tpl: &TemplateConfig, cover: bool) -> &'static str {
    match (cover, tpl.defaults.show_cover) {
        (true, false) => "optional_cover",
        (true, true) => "cover",
        (false, _) => "body",
    }
}

pub(crate) fn template_picker(
    state: &ExportDialogState,
    lang: UiLanguage,
    p: Palette,
    cb: GalleryCb,
) -> impl IntoElement {
    let current = state.selected_template();
    let mut content = div().flex_1().min_w_0().flex().flex_col().gap(px(4.));
    if let Some(t) = current {
        content = content
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(
                        line(t.display_name(lang.is_english()).to_owned(), p.ink, 15.)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .child(
                        line(
                            label(lang, if t.builtin { "builtin" } else { "custom" }),
                            p.accent,
                            11.5,
                        )
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .flex_shrink_0()
                        .bg(Palette::hsla(p.accent_soft)),
                    ),
            )
            .child(line(description(t, lang), p.muted, 12.5).when(!t.builtin, |d| d.truncate()));
    } else {
        content = content.child(line(label(lang, "missing"), p.danger, 13.));
    }
    div()
        .id("exp-template-picker")
        .cursor_pointer()
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .p(px(13.))
        .rounded(px(9.))
        .border_1()
        .border_color(Palette::hsla(p.border))
        .bg(Palette::hsla(p.surface))
        .hover(move |s| s.border_color(Palette::hsla(p.accent)))
        .child(content)
        .child(
            line(label(lang, "browse"), p.accent, 13.)
                .font_weight(FontWeight::SEMIBOLD)
                .flex_shrink_0(),
        )
        .child(line("Alt+T", p.muted, 11.5).flex_shrink_0())
        .child(
            gpui_kit::svg()
                .path("marktype/editor/chevron-right.svg")
                .size(px(15.))
                .text_color(Palette::hsla(p.accent)),
        )
        .on_click(move |_, w, cx| cb(Open, w, cx))
}

struct View<'a> {
    lang: UiLanguage,
    pal: Palette,
    cb: &'a GalleryCb,
    busy: bool,
}

impl View<'_> {
    fn button(&self, id: &'static str, key: &str, action: GalleryAction) -> UiButton {
        let cb = self.cb.clone();
        let text = if key.contains('.') {
            tr(self.lang, key)
        } else {
            label(self.lang, key)
        };
        UiButton::new(id, text, self.pal)
            .disabled(self.busy)
            .on_click(move |_, w, cx| cb(action, w, cx))
    }

    fn modal(&self, id: &'static str, key: &str, width: f32) -> UiDialog {
        let cb = self.cb.clone();
        UiDialog::new(id, label(self.lang, key), self.pal)
            .width(width)
            .on_dismiss(move |w, cx| cb(Back, w, cx))
    }

    fn back(&self) -> UiButton {
        self.button("gallery-back", "back", Back)
            .tone(ButtonTone::Ghost)
    }
}

impl Gallery {
    fn apply_label(&self) -> &'static str {
        if self.from_settings {
            "set_default"
        } else {
            "apply"
        }
    }

    pub(in crate::desktop) fn dialog(
        &self,
        state: &ExportDialogState,
        lang: UiLanguage,
        pal: Palette,
        window: &Window,
        cb: GalleryCb,
    ) -> UiDialog {
        let v = View {
            lang,
            pal,
            cb: &cb,
            busy: self.pending.is_some(),
        };
        let Some(tpl) = state.templates.get(self.index) else {
            return v
                .modal("template-empty", "library", 480.)
                .child(line(label(lang, "missing"), pal.danger, 14.))
                .footer_action(v.back());
        };
        let mut dialog = match &self.pane {
            Pane::Browse => self.browse(state, tpl, &v, window),
            Pane::Import(input) => v
                .modal("template-import", "import_title", 580.)
                .child(line(label(lang, "import_help"), pal.ink, 14.))
                .child(labeled_field(label(lang, "path"), input, pal))
                .child(UiInlineNotice::new(
                    FeedbackTone::Warning,
                    label(lang, "trust"),
                    pal,
                ))
                .footer_action(v.back())
                .footer_action(v.button("gallery-choose", "choose", PickFile))
                .footer_action(
                    v.button("gallery-install", "import", Install)
                        .tone(ButtonTone::Primary),
                ),
            Pane::Issues => v
                .modal("template-issues", "issues_title", 600.)
                .child(line(label(lang, "issues_help"), pal.ink, 14.))
                .child(line(state.template_issues.join("\n\n"), pal.muted, 13.))
                .footer_action(v.back()),
            Pane::Create(draft) => draft.dialog(tpl, &v),
            Pane::Zoom { cover } => {
                let mut dialog = v.modal("template-zoom", page_label(tpl, *cover), 820.);
                if let Some(pair) = &self.sheets[self.index] {
                    let width = (f32::from(window.viewport_size().width) - 105.).clamp(100., 750.);
                    dialog = dialog.child(
                        div()
                            .flex()
                            .justify_center()
                            .bg(Palette::hsla(pal.surface))
                            .child(page_image(pair[usize::from(!cover)].clone(), width)),
                    );
                }
                dialog
                    .footer_action(v.back())
                    .footer_action(v.button(
                        "gallery-switch",
                        page_label(tpl, !cover),
                        Zoom(!cover),
                    ))
                    .footer_action(
                        v.button("gallery-zoom-apply", self.apply_label(), Apply)
                            .tone(ButtonTone::Primary),
                    )
            }
        };
        if v.busy {
            dialog = dialog.child(UiInlineNotice::new(
                FeedbackTone::Info,
                label(lang, "loading"),
                pal,
            ));
        } else if let Some((tone, msg)) = &self.notice {
            dialog = dialog.child(UiInlineNotice::new(*tone, msg.clone(), pal));
        }
        dialog
    }

    fn browse(
        &self,
        state: &ExportDialogState,
        tpl: &TemplateConfig,
        v: &View<'_>,
        window: &Window,
    ) -> UiDialog {
        let p = v.pal;
        let lang = v.lang;
        let en = lang.is_english();
        let viewport = window.viewport_size();
        let avail = (f32::from(viewport.width) - 82.).clamp(240., 790.);
        let narrow = avail < 610.;
        let list_width = if narrow {
            avail
        } else {
            (avail * 0.29).max(190.)
        };
        let right = if narrow {
            avail
        } else {
            avail - list_width - 20.
        };
        let height = (f32::from(viewport.height) - 228.).clamp(320., 495.);
        let mut list = div()
            .id("template-list")
            .w(px(list_width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .max_h(px(if narrow { 148. } else { height }))
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for (i, t) in state.templates.iter().enumerate() {
            let selected = i == self.index;
            let cb = v.cb.clone();
            let thumb = if let Some(pair) = &self.sheets[i] {
                page_image(pair[usize::from(!t.defaults.show_cover)].clone(), 31.)
                    .into_any_element()
            } else {
                div()
                    .w(px(31.))
                    .h(px(44.))
                    .rounded(px(3.))
                    .bg(Palette::hsla(p.surface))
                    .border_1()
                    .border_color(Palette::hsla(p.border))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        gpui_kit::svg()
                            .path("marktype/editor/file.svg")
                            .size(px(16.))
                            .text_color(Palette::hsla(p.muted)),
                    )
                    .into_any_element()
            };
            let tags = if en && !t.tags_en.is_empty() {
                &t.tags_en
            } else {
                &t.tags
            };
            let hint = if !t.builtin || tags.is_empty() {
                label(lang, if t.builtin { "builtin" } else { "custom" })
            } else {
                tags.iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            };
            list = list.child(
                div()
                    .id(("template-item", i))
                    .cursor_pointer()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(10.))
                    .p(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(Palette::hsla(if selected { p.accent } else { p.paper }))
                    .bg(Palette::hsla(if selected {
                        p.accent_soft
                    } else {
                        p.paper
                    }))
                    .when(!selected, |d| {
                        d.hover(move |s| {
                            s.bg(Palette::hsla(p.hover))
                                .border_color(Palette::hsla(p.hover))
                        })
                    })
                    .child(thumb)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                line(
                                    t.display_name(en).to_owned(),
                                    if selected { p.accent } else { p.ink },
                                    13.5,
                                )
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                            )
                            .child(line(hint, p.muted, 11.8).truncate()),
                    )
                    .on_click(move |_, w, cx| cb(Select(i), w, cx)),
            );
        }

        let mut info = div()
            .w(px(right))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                line(tpl.display_name(en).to_owned(), p.ink, 17.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            )
            .child(line(description(tpl, lang), p.muted, 13.));
        if let Some(pair) = &self.sheets[self.index] {
            let width = ((right - 52.) / 2.).min((height - 159.) / 1.42).max(75.);
            let mut spread = div()
                .flex()
                .w_full()
                .justify_center()
                .gap(px(16.))
                .rounded(px(9.))
                .bg(Palette::hsla(p.surface))
                .py(px(13.));
            for (idx, image) in pair.iter().enumerate() {
                let cover = idx == 0;
                let cb = v.cb.clone();
                spread = spread.child(
                    div()
                        .id(("gallery-page", idx))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .border_1()
                                .border_color(Palette::hsla(p.border))
                                .shadow_sm()
                                .hover(move |s| s.border_color(Palette::hsla(p.accent)))
                                .child(page_image(image.clone(), width)),
                        )
                        .child(line(label(lang, page_label(tpl, cover)), p.ink, 12.))
                        .on_click(move |_, w, cx| cb(Zoom(cover), w, cx)),
                );
            }
            let mut actions = div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(6.))
                .child(line(label(lang, "enlarge"), p.muted, 12.));
            if !self.read_only {
                actions = actions.child(
                    v.button("gallery-copy", "new", New)
                        .scale(ButtonScale::Sm)
                        .editor_icon("copy"),
                );
            }
            info = info.child(spread).child(actions);
        } else {
            let installed = matches!(state.typst_status, TypstAvailability::Found { .. });
            let file = tpl
                .source_path
                .as_deref()
                .map(|path| {
                    path.ancestors()
                        .find(|dir| dir.ends_with("templates"))
                        .and_then(|root| path.strip_prefix(root).ok())
                        .unwrap_or(path)
                })
                .unwrap_or_else(|| std::path::Path::new(""))
                .to_string_lossy()
                .into_owned();
            let mut details = div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(13.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(line(label(lang, "entry_file"), p.muted, 12.))
                        .child(
                            line(file, p.ink, 14.)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        ),
                );
            for (name, enabled) in [
                ("export.show_cover", tpl.defaults.show_cover),
                ("export.show_toc", tpl.defaults.show_toc),
                ("export.shift_headings", tpl.defaults.shift_headings),
            ] {
                details = details.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(line(tr(lang, name), p.ink, 13.))
                        .child(line(
                            label(lang, if enabled { "on" } else { "off" }),
                            if enabled { p.accent } else { p.muted },
                            13.,
                        )),
                );
            }
            let mut card = div()
                .bg(Palette::hsla(p.surface))
                .rounded(px(9.))
                .p(px(20.))
                .flex()
                .items_center()
                .gap(px(22.))
                .child(details);
            if let Some((index, image)) = &self.last_sample
                && *index == self.index
                && right > 380.
            {
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .shadow_sm()
                                .child(page_image(image.clone(), (right * 0.28).min(145.))),
                        )
                        .child(line(label(lang, "sample_page"), p.muted, 11.5)),
                );
            }
            info = info
                .child(card)
                .child(line(
                    label(lang, if installed { "custom_hint" } else { "no_typst" }),
                    p.muted,
                    13.,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            v.button("gallery-sample", "sample", Sample)
                                .editor_icon("eye")
                                .disabled(!installed || v.busy),
                        )
                        .child(
                            v.button("gallery-reveal", "reveal", Reveal)
                                .tone(ButtonTone::Ghost)
                                .editor_icon("folder"),
                        ),
                );
        }

        let mut dialog = v.modal("template-library", "library", 840.).child(
            div()
                .flex()
                .when(narrow, |d| d.flex_col())
                .gap(px(18.))
                .child(list)
                .child(info),
        );
        if self.read_only {
            dialog = dialog.child(line(label(lang, "preview_only"), p.muted, 12.5));
        } else {
            if !state.template_issues.is_empty() {
                let cb = v.cb.clone();
                dialog = dialog.child(
                    UiButton::new(
                        "gallery-issues",
                        tr_count(lang, "gallery.issues", state.template_issues.len()),
                        p,
                    )
                    .tone(ButtonTone::Secondary)
                    .scale(ButtonScale::Sm)
                    .on_click(move |_, w, cx| cb(Issues, w, cx)),
                );
            }
            dialog = dialog
                .footer_action(
                    v.button("gallery-import", "import", Import)
                        .editor_icon("plus"),
                )
                .footer_action(
                    v.button("gallery-folder", "folder", Folder)
                        .editor_icon("folder")
                        .tone(ButtonTone::Ghost),
                )
                .footer_action(
                    v.button("gallery-refresh", "refresh", Refresh)
                        .editor_icon("refresh")
                        .tone(ButtonTone::Ghost),
                )
                .footer_action(div().flex_1());
        }
        dialog
            .footer_action(
                v.button("gallery-cancel", "dialogs.cancel", Back)
                    .tone(ButtonTone::Ghost),
            )
            .footer_action(
                v.button("gallery-apply", self.apply_label(), Apply)
                    .tone(ButtonTone::Primary),
            )
    }
}

fn page_image(image: Arc<Image>, width: f32) -> impl IntoElement {
    img(image)
        .w(px(width))
        .h(px(width * 1.414))
        .object_fit(ObjectFit::Contain)
        .flex_shrink_0()
}

impl Draft {
    fn dialog(&self, tpl: &TemplateConfig, v: &View<'_>) -> UiDialog {
        let p = v.pal;
        let lang = v.lang;
        let mut colors = div().flex().flex_wrap().gap(px(7.));
        for (i, &(key, color)) in ACCENTS.iter().enumerate() {
            let active = self.accent == i;
            let cb = v.cb.clone();
            colors = colors.child(
                div()
                    .id(("new-template-accent", i))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(7.))
                    .border_1()
                    .bg(Palette::hsla(if active { p.accent_soft } else { p.paper }))
                    .border_color(Palette::hsla(if active { p.accent } else { p.border }))
                    .hover(move |s| s.border_color(Palette::hsla(p.accent)))
                    .when(color != 0, |d| {
                        d.child(div().size(px(13.)).rounded_full().bg(rgb(color)))
                    })
                    .child(line(label(lang, key), p.ink, 13.))
                    .on_click(move |_, w, cx| cb(Accent(i), w, cx)),
            );
        }
        let cover = v.cb.clone();
        let toc = v.cb.clone();
        v.modal(
            "template-copy",
            "copy_title",
            if lang.is_english() { 680. } else { 584. },
        )
        .child(line(
            tr_name(
                lang,
                "gallery.based_on",
                tpl.display_name(lang.is_english()),
            ),
            p.muted,
            13.,
        ))
        .child(labeled_field(label(lang, "name"), &self.name, p))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(line(label(lang, "accent"), p.muted, 13.))
                .child(colors),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(15.))
                .flex_wrap()
                .child(line(label(lang, "defaults"), p.muted, 13.))
                .child(
                    UiSwitch::new("copy-cover", self.cover)
                        .label(tr(lang, "export.show_cover"))
                        .on_toggle(move |value, w, cx| cover(Cover(value), w, cx)),
                )
                .child(
                    UiSwitch::new("copy-toc", self.toc)
                        .label(tr(lang, "export.show_toc"))
                        .on_toggle(move |value, w, cx| toc(Toc(value), w, cx)),
                ),
        )
        .child(line(label(lang, "editable"), p.muted, 13.))
        .footer_action(v.back())
        .footer_action(
            v.button("gallery-save", "save", Save)
                .tone(ButtonTone::Primary),
        )
    }
}
