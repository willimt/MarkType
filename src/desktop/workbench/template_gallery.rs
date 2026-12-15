//! Template selection is staged. Only Apply changes the document export state.
use super::*;
use crate::desktop::export_dialog::gallery::{Draft, Gallery, customize};
use crate::export::typst::{
    preview::PreviewDocument,
    templates::{TemplateConfig, create_template_copy, import_template},
};
use std::sync::Arc;

enum Job {
    Create(Box<TemplateConfig>, String),
    Import(PathBuf),
    Refresh(String),
}

impl Job {
    fn run(self, dir: &Path, lang: crate::i18n::UiLanguage) -> Result<(String, String), String> {
        let en = lang.is_english();
        let (t, key) = match self {
            Job::Create(template, name) => (
                create_template_copy(dir, &template, &name, en)?,
                "gallery.created",
            ),
            Job::Import(path) => (import_template(dir, &path, en)?, "gallery.imported"),
            Job::Refresh(id) => return Ok((id, tr(lang, "gallery.updated"))),
        };
        let notice = tr_name(lang, key, t.display_name(en));
        Ok((t.id, notice))
    }
}

impl Workbench {
    pub(super) fn close_gallery(&mut self, cx: &mut Context<Self>) {
        if let Some(gallery) = self.export.gallery.take() {
            gallery.release(cx);
        }
    }

    pub(super) fn gallery_action(
        &mut self,
        action: GalleryAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use GalleryAction::*;
        let lang = self.prefs.language;
        let from_settings = self.overlay == OverlayKind::Settings(SettingsTab::Export);
        if from_settings
            && matches!(action, Open)
            && !self.export.running
            && self.export.preview.is_none()
        {
            self.export.format = ExportFormat::TypstPdf;
            self.export.typst_status = crate::export::typst::runner::detect_typst();
            self.overlay = OverlayKind::Export;
        }
        if self.overlay != OverlayKind::Export
            || self.export.format != ExportFormat::TypstPdf
            || self.export.running
            || self.export.preview.is_some()
        {
            return;
        }
        if matches!(action, Open) && self.export.gallery.is_none() {
            window.focus(&self.wb_focus, cx);
            self.export.gallery = Some(Gallery::new(
                &self.export.templates,
                &self.export.template_id,
                lang.is_english(),
                self.preview,
                from_settings,
            ));
            cx.notify();
            return;
        }
        let Some(g) = &mut self.export.gallery else {
            return;
        };
        if g.pending.is_some() {
            return;
        }
        if matches!(action, Back) {
            if matches!(g.pane, GalleryPane::Browse) {
                if g.from_settings {
                    self.overlay = OverlayKind::Settings(SettingsTab::Export);
                }
                self.close_gallery(cx);
            } else {
                g.pane = GalleryPane::Browse;
                g.notice = None;
            }
            window.focus(&self.wb_focus, cx);
            cx.notify();
            return;
        }
        let Some(tpl) = self.export.templates.get(g.index) else {
            return;
        };
        if g.read_only && !matches!(action, Apply | Select(_) | Zoom(_)) {
            return;
        }
        let dir = user_templates_dir(&self.app_data_dir);
        match action {
            Apply => {
                self.export.template_id.clone_from(&tpl.id);
                self.export.template_path.clone_from(&tpl.source_path);
                if g.from_settings {
                    self.prefs.default_typst_template.clone_from(&tpl.id);
                    self.persist_prefs();
                    self.overlay = OverlayKind::Settings(SettingsTab::Export);
                } else {
                    self.export.apply_template_defaults();
                }
                self.close_gallery(cx);
                window.focus(&self.wb_focus, cx);
            }
            Select(index) if index < self.export.templates.len() => {
                g.index = index;
                g.notice = None;
                g.scroll.scroll_to_item(index);
            }
            Zoom(cover) if tpl.builtin => {
                g.pane = GalleryPane::Zoom { cover };
            }
            New if tpl.builtin => {
                let default = tr_name(
                    lang,
                    "gallery.suggested",
                    tpl.display_name(lang.is_english()),
                );
                let name = cx.new(|cx| InputState::new(window, cx).default_value(default));
                Self::focus_input(&name, window, cx);
                g.notice = None;
                g.pane = GalleryPane::Create(Draft {
                    name,
                    accent: 0,
                    cover: tpl.defaults.show_cover,
                    toc: tpl.defaults.show_toc,
                });
            }
            Accent(_) | Cover(_) | Toc(_) | Save => {
                let GalleryPane::Create(draft) = &mut g.pane else {
                    return;
                };
                match action {
                    Accent(i) => draft.accent = i,
                    Cover(v) => draft.cover = v,
                    Toc(v) => draft.toc = v,
                    Save => {
                        let name = draft.name.read(cx).value().to_string();
                        let template = customize(tpl, draft);
                        self.change_library(Job::Create(Box::new(template), name), window, cx);
                    }
                    _ => unreachable!(),
                }
            }
            Folder => match std::fs::create_dir_all(&dir) {
                Ok(()) => cx.open_with_system(&system_open_path(&dir)),
                Err(e) => g.notice = Some((FeedbackTone::Error, e.to_string())),
            },
            Reveal => {
                if let Some(path) = &tpl.source_path
                    && path.is_file()
                {
                    cx.reveal_path(&system_open_path(path));
                } else {
                    g.notice = Some((FeedbackTone::Error, tr(lang, "gallery.missing")));
                }
            }
            Import => {
                let input = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(tr(lang, "gallery.path_hint"))
                });
                Self::focus_input(&input, window, cx);
                g.notice = None;
                g.pane = GalleryPane::Import(input);
            }
            PickFile => {
                let GalleryPane::Import(input) = &g.pane else {
                    return;
                };
                let input = input.clone();
                self.choose_template_file(input, window, cx);
            }
            Install => {
                let GalleryPane::Import(input) = &g.pane else {
                    return;
                };
                let value = input.read(cx).value();
                let path = PathBuf::from(value.trim().trim_matches('"'));
                if path.is_absolute() {
                    self.change_library(Job::Import(path), window, cx);
                } else {
                    g.notice = Some((FeedbackTone::Error, tr(lang, "gallery.path_hint")));
                }
            }
            Issues => {
                g.notice = None;
                g.pane = GalleryPane::Issues;
            }
            Refresh => {
                let id = tpl.id.clone();
                self.change_library(Job::Refresh(id), window, cx);
            }
            Sample if !tpl.builtin => {
                let english = lang.is_english();
                let markdown = if english {
                    include_str!("../../../assets/template-samples/en.md")
                } else {
                    include_str!("../../../assets/template-samples/zh.md")
                };
                let mut metadata = default_metadata_for_doc(markdown, "MarkType");
                metadata.show_cover = tpl.defaults.show_cover;
                metadata.show_toc = tpl.defaults.show_toc;
                metadata.toc_depth = tpl.defaults.toc_depth.clamp(1, 5);
                metadata.shift_headings = tpl.defaults.shift_headings;
                metadata.print_friendly = Some(tpl.defaults.print_friendly);
                let id = tpl.id.clone();
                let source = tpl.source_path.clone();
                window.focus(&self.wb_focus, cx);
                self.render_pdf_page(
                    1,
                    false,
                    move || {
                        PreviewDocument::prepare(
                            markdown,
                            None,
                            (&id, source.as_deref()),
                            Some(&dir),
                            metadata,
                            None,
                            english,
                        )
                    },
                    cx,
                );
            }
            _ => return,
        }
        cx.notify();
    }

    fn choose_template_file(
        &mut self,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr(self.prefs.language, "gallery.choose").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = rx.await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |wb, cx| {
                    let Some(g) = &mut wb.export.gallery else {
                        return;
                    };
                    if !matches!(&g.pane, GalleryPane::Import(current) if current == &input)
                        || wb.overlay != OverlayKind::Export
                        || g.pending.is_some()
                    {
                        return;
                    }
                    match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.into_iter().next() {
                                input.update(cx, |field, cx| {
                                    field.set_value(path.to_string_lossy().into_owned(), window, cx)
                                });
                                Self::focus_input(&input, window, cx);
                                g.notice = None;
                            }
                        }
                        Ok(Err(err)) => g.notice = Some((FeedbackTone::Error, err.to_string())),
                        _ => {}
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn change_library(&mut self, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &mut self.export.gallery else {
            return;
        };
        if self.preview || g.pending.is_some() {
            return;
        }
        let token = Arc::new(());
        g.pending = Some(token.clone());
        let dir = user_templates_dir(&self.app_data_dir);
        let lang = self.prefs.language;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    job.run(&dir, lang).map(|(id, notice)| {
                        let (templates, issues) = scan_templates(Some(&dir), lang.is_english());
                        (id, notice, templates, issues)
                    })
                })
                .await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |wb, cx| {
                    let Some(g) = &mut wb.export.gallery else {
                        return;
                    };
                    if !g.pending.as_ref().is_some_and(|t| Arc::ptr_eq(t, &token)) {
                        return;
                    }
                    g.pending = None;
                    match result {
                        Err(err) => g.notice = Some((FeedbackTone::Error, err)),
                        Ok((id, notice, templates, issues)) => {
                            let mut next = Gallery::new(
                                &templates,
                                &id,
                                lang.is_english(),
                                false,
                                g.from_settings,
                            );
                            next.notice = Some(if templates.iter().any(|t| t.id == id) {
                                (FeedbackTone::Success, notice)
                            } else {
                                (FeedbackTone::Warning, tr(lang, "gallery.missing"))
                            });
                            wb.close_gallery(cx);
                            wb.export.templates = templates;
                            wb.export.template_issues = issues;
                            wb.export.gallery = Some(next);
                            window.focus(&wb.wb_focus, cx);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
