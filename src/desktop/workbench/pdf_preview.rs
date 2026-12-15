//! PDF preview owns a frozen Typst build. Returning to settings drops it, so
//! the next preview always picks up edited fields and the current document.
use super::*;
use crate::desktop::export_dialog::pdf_preview::{PreviewAction, PreviewState, ReadyPage};
use crate::export::typst::preview::PreviewDocument;
use std::sync::Arc;

/// Dropping the state invalidates the weak render ticket even when no page
/// has arrived yet. Only a finished page owns assets that need releasing.
fn take_ready_page(preview: &mut Option<PreviewState>) -> Option<ReadyPage> {
    preview.take()?.result?.ok()
}

impl Workbench {
    pub(super) fn close_pdf_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(ready) = take_ready_page(&mut self.export.preview) {
            let document = ready.release(cx);
            cx.background_executor()
                .spawn(async move { drop(document) })
                .detach();
        }
    }

    pub(super) fn pdf_preview(
        &mut self,
        action: PreviewAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export.running || self.export.format != ExportFormat::TypstPdf {
            return;
        }
        match action {
            PreviewAction::Back => {
                self.close_pdf_preview(cx);
                cx.notify();
            }
            PreviewAction::ToggleZoom => {
                if let Some(state) = &mut self.export.preview {
                    state.fit_width = !state.fit_width;
                    cx.notify();
                }
            }
            PreviewAction::Next | PreviewAction::Previous => {
                let Some(state) = &mut self.export.preview else {
                    return;
                };
                let page = if matches!(action, PreviewAction::Next) {
                    state.page.saturating_add(1)
                } else {
                    state.page.saturating_sub(1)
                };
                if !matches!(&state.result, Some(Ok(ready)) if (1..=ready.total).contains(&page)) {
                    return;
                }
                let Some(Ok(ready)) = state.result.take() else {
                    return;
                };
                let fit_width = state.fit_width;
                let document = ready.release(cx);
                self.render_pdf_page(page, fit_width, move || Ok(document), cx);
            }
            PreviewAction::Open => {
                if self.export.preview.is_some() {
                    return;
                }
                if !self.read_export_inputs(cx) {
                    return;
                }
                let Some(tab) = self
                    .tabs
                    .iter()
                    .find(|t| Some(t.id) == self.export.source_id)
                else {
                    self.export
                        .set_form_error(tr(self.prefs.language, "export.source_closed"));
                    cx.notify();
                    return;
                };
                let markdown = tab.writer.update(cx, |v, _| v.snapshot_markdown());
                let doc_dir = tab.writer.read(cx).base_dir.clone();
                let mut metadata = self.export.metadata.clone();
                metadata.print_friendly = Some(self.export.light_print);
                let template_id = self.export.template_id.clone();
                let template_path = self.export.template_path.clone();
                let custom_dir = (!self.preview).then(|| user_templates_dir(&self.app_data_dir));
                let english = self.prefs.language.is_english();
                window.focus(&self.wb_focus, cx);
                self.render_pdf_page(
                    1,
                    false,
                    move || {
                        PreviewDocument::prepare(
                            &markdown,
                            doc_dir.as_deref(),
                            (&template_id, template_path.as_deref()),
                            custom_dir.as_deref(),
                            metadata,
                            Some(&|code| {
                                render_mermaid_svg(code, THEME_FAMILIES[0].light)
                                    .map(|(svg, _, _)| svg)
                            }),
                            english,
                        )
                    },
                    cx,
                );
            }
        }
    }

    pub(super) fn render_pdf_page(
        &mut self,
        page: usize,
        fit_width: bool,
        prepare: impl FnOnce() -> Result<PreviewDocument, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let token = Arc::new(());
        let current = Arc::downgrade(&token);
        self.export.preview = Some(PreviewState {
            token,
            page,
            fit_width,
            result: None,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ticket = current.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut document = prepare()?;
                    let image = document.render(page, || ticket.strong_count() == 0)?;
                    Ok(ReadyPage::new(document, image))
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if let Some(state) = &mut wb.export.preview
                    && current.ptr_eq(&Arc::downgrade(&state.token))
                {
                    if page == 1
                        && let Some(gallery) = &mut wb.export.gallery
                        && let Ok(ready) = &result
                    {
                        gallery.remember_sample(ready.image.clone(), cx);
                    }
                    state.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_an_unfinished_preview_invalidates_its_render_ticket() {
        let token = Arc::new(());
        let ticket = Arc::downgrade(&token);
        let mut preview = Some(PreviewState {
            token,
            page: 1,
            fit_width: false,
            result: None,
        });
        assert!(take_ready_page(&mut preview).is_none());
        assert!(preview.is_none());
        assert!(ticket.upgrade().is_none());
    }
}
