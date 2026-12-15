//! A separate sheet inside the export dialog keeps the controls accessible on narrow screens.
use super::*;
use crate::export::typst::preview::{PreviewDocument, PreviewPage};
use crate::i18n::tr_count;
use gpui_kit::{Image, ImageFormat, ObjectFit, RenderOnce, StyledImage, img};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(crate) enum PreviewAction {
    Open,
    Back,
    Previous,
    Next,
    ToggleZoom,
}

pub(crate) type PreviewCb = Rc<dyn Fn(PreviewAction, &mut Window, &mut App)>;

pub(crate) struct PreviewState {
    pub token: Arc<()>,
    pub page: usize,
    pub fit_width: bool,
    pub result: Option<Result<ReadyPage, String>>,
}

pub(crate) struct ReadyPage {
    pub source: PreviewDocument,
    pub total: usize,
    pub image: Arc<Image>,
    aspect: f32,
    warnings: usize,
}

impl ReadyPage {
    pub fn new(source: PreviewDocument, page: PreviewPage) -> Self {
        Self {
            source,
            total: page.total,
            image: Arc::new(Image::from_bytes(ImageFormat::Png, page.png)),
            aspect: page.aspect,
            warnings: page.warnings,
        }
    }

    pub fn release(self, cx: &mut App) -> PreviewDocument {
        self.image.remove_asset(cx);
        self.source
    }
}

impl PreviewState {
    pub(super) fn dialog(
        &self,
        lang: UiLanguage,
        pal: Palette,
        on_action: PreviewCb,
        on_export: Option<BoolCb>,
    ) -> UiDialog {
        let sample = on_export.is_none();
        let mut title = tr(
            lang,
            if sample {
                "gallery.sample_title"
            } else {
                "export.preview_open"
            },
        );
        if let Some(Ok(ready)) = &self.result {
            title.push_str(&format!("    {} / {}", self.page, ready.total));
        }
        let back = on_action.clone();
        let mut dialog = UiDialog::new("pdf-preview", title, pal)
            .width(860.0)
            .on_dismiss(move |w, cx| back(PreviewAction::Back, w, cx));
        let button = |id: &'static str, key: &str, action: PreviewAction| {
            let cb = on_action.clone();
            UiButton::new(id, tr(lang, key), pal).on_click(move |_, w, cx| cb(action, w, cx))
        };
        dialog = dialog.footer_action(
            button(
                "preview-back",
                if sample {
                    "gallery.back"
                } else {
                    "export.preview_back"
                },
                PreviewAction::Back,
            )
            .tone(ButtonTone::Ghost),
        );
        let ready = match &self.result {
            Some(Ok(ready)) => ready,
            Some(Err(err)) => {
                let message = format!("{}\n{err}", tr(lang, "export.preview_failed"));
                return dialog.child(UiInlineNotice::new(FeedbackTone::Error, message, pal));
            }
            None => {
                return dialog.child(UiInlineNotice::new(
                    FeedbackTone::Info,
                    tr_count(lang, "export.preview_loading", self.page),
                    pal,
                ));
            }
        };
        if ready.warnings > 0 {
            dialog = dialog.child(UiInlineNotice::new(
                FeedbackTone::Warning,
                tr_count(
                    lang,
                    if sample {
                        "gallery.sample_warnings"
                    } else {
                        "export.preview_warnings"
                    },
                    ready.warnings,
                ),
                pal,
            ));
        }
        let zoom = if self.fit_width {
            "export.preview_fit_page"
        } else {
            "export.preview_fit_width"
        };
        let dialog = dialog
            .child(PageSurface {
                image: ready.image.clone(),
                aspect: ready.aspect,
                fit_width: self.fit_width,
                pal,
            })
            .footer_action(button("preview-zoom", zoom, PreviewAction::ToggleZoom))
            .footer_action(
                button(
                    "preview-prev",
                    "export.preview_prev",
                    PreviewAction::Previous,
                )
                .disabled(self.page <= 1),
            )
            .footer_action(
                button("preview-next", "export.preview_next", PreviewAction::Next)
                    .disabled(self.page >= ready.total),
            );
        if let Some(on_export) = on_export {
            dialog.footer_action(
                UiButton::new("preview-export", tr(lang, "export.export_btn"), pal)
                    .tone(ButtonTone::Primary)
                    .on_click(move |_, w, cx| {
                        on_action(PreviewAction::Back, w, cx);
                        on_export(false, w, cx);
                    }),
            )
        } else {
            dialog
        }
    }
}

#[derive(IntoElement)]
struct PageSurface {
    image: Arc<Image>,
    aspect: f32,
    fit_width: bool,
    pal: Palette,
}

impl RenderOnce for PageSurface {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let viewport = window.viewport_size();
        let mut width = (f32::from(viewport.width) - 106.0).clamp(100.0, 786.0);
        if !self.fit_width {
            width = width.min((f32::from(viewport.height) - 225.0).max(180.0) * self.aspect);
        }
        div()
            .w_full()
            .flex()
            .justify_center()
            .py(px(10.0))
            .rounded(px(6.0))
            .bg(Palette::hsla(self.pal.surface))
            .child(
                img(self.image)
                    .w(px(width))
                    .h(px(width / self.aspect))
                    .object_fit(ObjectFit::Contain),
            )
    }
}
