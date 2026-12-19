//! Image storage settings and write-only credential inputs.

use super::s3_config::credential_scope;
use super::*;
use crate::desktop::settings_view::storage_provider_label;
use crate::desktop::ui::UiSegmented;
use crate::preferences::{S3Settings, StorageProvider};

#[derive(Clone, PartialEq)]
enum Origin {
    Settings,
    Drop(Rc<image_drop::DroppedImages>),
    Results,
}

#[derive(Clone, PartialEq)]
pub(crate) struct S3Form {
    origin: Origin,
    provider: StorageProvider,
    endpoint: Entity<InputState>,
    bucket: Entity<InputState>,
    region: Entity<InputState>,
    prefix: Entity<InputState>,
    public_base_url: Entity<InputState>,
    access: Entity<InputState>,
    secret: Entity<InputState>,
    notice: Option<(FeedbackTone, String)>,
    confirm_remove: bool,
    testing: bool,
}

// Never carry a bucket, endpoint or CDN from one service to another. Switching
// back to the saved service restores only its public settings.
fn provider_settings(saved: &S3Settings, provider: StorageProvider) -> S3Settings {
    if saved.provider == provider {
        return saved.clone();
    }
    if provider == StorageProvider::S3 {
        return S3Settings::default();
    }
    S3Settings {
        provider,
        region: String::new(),
        ..Default::default()
    }
}

impl S3Form {
    pub(super) fn back(&self) -> OverlayKind {
        match &self.origin {
            Origin::Settings => OverlayKind::Settings(SettingsTab::Media),
            Origin::Drop(request) => OverlayKind::ImageDrop(request.clone()),
            Origin::Results => OverlayKind::ImageUploadResult,
        }
    }

    pub(super) fn dismiss_confirmation(&mut self) -> bool {
        std::mem::take(&mut self.confirm_remove)
    }

    fn empty_keys(&self, cx: &App) -> bool {
        self.access.read(cx).text().len() == 0 && self.secret.read(cx).text().len() == 0
    }

    fn can_remove(&self, saved: &S3Settings, cx: &App) -> bool {
        !saved.bucket.is_empty()
            && !matches!(self.notice, Some((FeedbackTone::Success, _)))
            && self.empty_keys(cx)
            && credential_scope(saved) == credential_scope(&self.settings(cx))
    }

    fn masked_key(window: &mut Window, cx: &mut Context<Workbench>) -> Entity<InputState> {
        let key = cx.new(|cx| InputState::new(window, cx).masked(true));
        cx.subscribe(&key, |wb, key, ev: &InputEvent, cx| {
            if let OverlayKind::S3Config(form) = &mut wb.overlay
                && matches!(ev, InputEvent::Change)
                && (key == form.access || key == form.secret)
            {
                form.notice = None;
                cx.notify();
            }
        })
        .detach();
        key
    }

    fn fields(&self) -> [&Entity<InputState>; 7] {
        [
            &self.endpoint,
            &self.bucket,
            &self.region,
            &self.prefix,
            &self.public_base_url,
            &self.access,
            &self.secret,
        ]
    }

    pub(super) fn input_focused(&self, window: &Window, cx: &App) -> bool {
        !self.confirm_remove
            && self
                .fields()
                .iter()
                .any(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    fn settings(&self, cx: &App) -> S3Settings {
        let text = |i: &Entity<InputState>| i.read(cx).value().trim().to_owned();
        S3Settings {
            provider: self.provider,
            endpoint: if self.provider == StorageProvider::S3 {
                text(&self.endpoint)
            } else {
                String::new()
            },
            bucket: text(&self.bucket),
            region: text(&self.region),
            prefix: text(&self.prefix),
            public_base_url: text(&self.public_base_url),
        }
    }
}

impl Workbench {
    pub(super) fn open_s3_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_storage_provider(self.prefs.s3.provider, window, cx);
    }

    fn show_storage_provider(
        &mut self,
        provider: StorageProvider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = provider_settings(&self.prefs.s3, provider);
        let (bucket_hint, region_hint) = match provider {
            StorageProvider::S3 => ("my-bucket", "auto"),
            StorageProvider::TencentCos => ("photos-1250000000", "ap-guangzhou"),
            StorageProvider::AliyunOss => ("my-bucket", "cn-hangzhou"),
        };
        let mut input = |value: &str, hint: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value.to_owned())
                    .placeholder(hint)
            })
        };
        let form = S3Form {
            origin: match &self.overlay {
                OverlayKind::ImageDrop(request) => Origin::Drop(request.clone()),
                OverlayKind::ImageUploadResult => Origin::Results,
                OverlayKind::S3Config(previous) => previous.origin.clone(),
                _ => Origin::Settings,
            },
            provider,
            endpoint: input(&saved.endpoint, "https://s3.example.com"),
            bucket: input(&saved.bucket, bucket_hint),
            region: input(&saved.region, region_hint),
            prefix: input(&saved.prefix, "images"),
            public_base_url: input(&saved.public_base_url, "https://cdn.example.com"),
            // Always start blank. Stored keys are never read into a view.
            access: S3Form::masked_key(window, cx),
            secret: S3Form::masked_key(window, cx),
            notice: None,
            confirm_remove: false,
            testing: false,
        };
        for field in [
            &form.endpoint,
            &form.bucket,
            &form.region,
            &form.prefix,
            &form.public_base_url,
        ] {
            cx.subscribe_in(field, window, |wb, field, ev: &InputEvent, _window, cx| {
                if let OverlayKind::S3Config(form) = &mut wb.overlay
                    && matches!(ev, InputEvent::Change)
                    && form.fields().contains(&field)
                {
                    if !matches!(form.notice, Some((FeedbackTone::Warning, _))) {
                        form.notice = None;
                    }
                    cx.notify();
                }
            })
            .detach();
        }
        let first = if provider == StorageProvider::S3 {
            &form.endpoint
        } else {
            &form.bucket
        };
        Self::focus_input(first, window, cx);
        self.overlay = OverlayKind::S3Config(Box::new(form));
        cx.notify();
    }

    fn close_s3_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let OverlayKind::S3Config(form) = &self.overlay {
            self.overlay = form.back();
            window.focus(&self.wb_focus, cx);
            cx.notify();
        }
    }

    fn apply_s3_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let OverlayKind::S3Config(form) = &self.overlay else {
            return;
        };
        if form.confirm_remove {
            return;
        }
        let lang = self.prefs.language;
        let settings = form.settings(cx);
        let result =
            if let Err(message) = crate::desktop::s3::validate(&settings, lang.is_english()) {
                Err(message)
            } else {
                let access = form.access.read(cx).value();
                let secret = form.secret.read(cx).value();
                if access.trim().is_empty() != secret.trim().is_empty() {
                    Err(tr(lang, "settings.s3_pair_required"))
                } else {
                    self.save_s3_config(settings, access.trim(), secret.trim())
                }
            };
        if let Err(message) = result {
            if let OverlayKind::S3Config(form) = &mut self.overlay {
                form.notice = Some((FeedbackTone::Error, message));
                cx.notify();
            }
        } else {
            self.close_s3_form(window, cx);
        }
    }

    fn confirm_s3_removal(&mut self, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let OverlayKind::S3Config(form) = &mut self.overlay {
            if confirm && !form.can_remove(&self.prefs.s3, cx) {
                return;
            }
            form.confirm_remove = confirm;
            window.focus(&self.wb_focus, cx);
            cx.notify();
        }
    }

    fn remove_s3_keys(&mut self, cx: &mut Context<Self>) {
        if !matches!(&self.overlay, OverlayKind::S3Config(form)
            if form.confirm_remove && form.can_remove(&self.prefs.s3, cx))
        {
            return;
        }
        let lang = self.prefs.language;
        let notice = match self.forget_s3_credentials() {
            Ok(()) => (FeedbackTone::Success, tr(lang, "settings.s3_keys_removed")),
            Err(message) => (FeedbackTone::Error, message),
        };
        if let OverlayKind::S3Config(form) = &mut self.overlay {
            form.confirm_remove = false;
            form.notice = Some(notice);
            cx.notify();
        }
    }

    fn test_s3_connection(&mut self, cx: &mut Context<Self>) {
        let OverlayKind::S3Config(form) = &self.overlay else {
            return;
        };
        if form.testing || form.confirm_remove {
            return;
        }
        let english = self.prefs.language.is_english();
        let settings = form.settings(cx);
        let typed_access = form.access.read(cx).value().trim().to_owned();
        let typed_secret = form.secret.read(cx).value().trim().to_owned();
        let keys = if typed_access.is_empty() && typed_secret.is_empty() {
            self.s3_keys(&settings)
        } else if typed_access.is_empty() != typed_secret.is_empty() {
            Err(tr(self.prefs.language, "settings.s3_pair_required"))
        } else {
            Ok((typed_access, typed_secret))
        };
        let (access, secret) = match keys {
            Ok(pair) => pair,
            Err(err) => {
                if let OverlayKind::S3Config(form) = &mut self.overlay {
                    form.notice = Some((FeedbackTone::Error, err));
                    cx.notify();
                }
                return;
            }
        };
        if let OverlayKind::S3Config(form) = &mut self.overlay {
            form.testing = true;
            form.notice = Some((
                FeedbackTone::Info,
                if english {
                    "Testing connection…".into()
                } else {
                    "正在测试连接…".into()
                },
            ));
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    crate::desktop::s3::test_connection(&settings, &access, &secret, english)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if let OverlayKind::S3Config(form) = &mut wb.overlay {
                    form.testing = false;
                    form.notice = Some(match outcome {
                        Ok(ok) => (FeedbackTone::Success, ok),
                        Err(err) => (FeedbackTone::Error, err),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_s3_config(
        &self,
        form: &S3Form,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> UiDialog {
        let lang = self.prefs.language;
        let t = |key: &str| tr(lang, key);
        let entity = cx.entity();
        if form.confirm_remove {
            return UiDialog::new("s3-confirm-remove", t("settings.s3_remove_keys"), pal)
                .on_dismiss(move |w, cx| {
                    entity.update(cx, |wb, cx| wb.confirm_s3_removal(false, w, cx))
                })
                .child(UiInlineNotice::new(
                    FeedbackTone::Warning,
                    tr_name(lang, "settings.s3_remove_explainer", &self.prefs.s3.bucket),
                    pal,
                ))
                .footer_action(
                    UiButton::new("s3-keep-keys", t("settings.s3_keep_keys"), pal)
                        .on_click(cx.listener(|wb, _, w, cx| wb.confirm_s3_removal(false, w, cx))),
                )
                .footer_action(
                    UiButton::new("s3-remove-confirm", t("settings.s3_confirm_remove"), pal)
                        .tone(ButtonTone::Danger)
                        .on_click(cx.listener(|wb, _, _, cx| wb.remove_s3_keys(cx))),
                );
        }
        let field = |key: &str, state: &Entity<InputState>| {
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .text_size(px(13.5))
                .text_color(Palette::hsla(pal.ink))
                .child(t(key))
                .child(UiTextField::new(state))
        };
        let storage = if cfg!(target_os = "windows") && !self.preview {
            t("settings.s3_windows")
        } else {
            t("settings.s3_session")
        };
        let mut selector = UiSegmented::new("image-storage-service", pal);
        for provider in [
            StorageProvider::S3,
            StorageProvider::TencentCos,
            StorageProvider::AliyunOss,
        ] {
            let entity = cx.entity();
            selector = selector.item(
                storage_provider_label(provider, lang),
                provider == form.provider,
                move |window, cx| {
                    entity.update(cx, |wb, cx| {
                        if let OverlayKind::S3Config(current) = &wb.overlay
                            && !current.confirm_remove
                            && current.provider != provider
                        {
                            wb.show_storage_provider(provider, window, cx);
                        }
                    });
                },
            );
        }
        let (access, secret) = match form.provider {
            StorageProvider::S3 => ("settings.s3_access", "settings.s3_secret"),
            StorageProvider::TencentCos => ("settings.cos_access", "settings.cos_secret"),
            StorageProvider::AliyunOss => ("settings.oss_access", "settings.oss_secret"),
        };
        let bucket_label = if form.provider == StorageProvider::TencentCos {
            "settings.cos_bucket_name"
        } else {
            "settings.s3_bucket_name"
        };
        let mut dialog = UiDialog::new("s3-config", t("settings.s3_storage"), pal)
            .width(624.0)
            .on_dismiss(move |w, cx| entity.update(cx, |wb, cx| wb.close_s3_form(w, cx)))
            .child(div().flex().justify_center().child(selector));
        let url_label = if form.provider == StorageProvider::S3 {
            dialog = dialog.child(field("settings.s3_endpoint", &form.endpoint));
            "settings.s3_public_url"
        } else {
            "settings.cloud_public_url"
        };
        let preview = crate::desktop::s3::preview_url(&form.settings(cx));
        let hint = preview.map_or_else(
            || t("settings.s3_url_hint"),
            |url| tr_name(lang, "settings.s3_url_preview", &url),
        );
        let english = lang.is_english();
        let current_settings = form.settings(cx);
        let saved_keys = self.has_saved_s3_keys(&current_settings);
        let key_badge = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .text_color(Palette::hsla(if saved_keys {
                pal.success
            } else {
                pal.muted
            }))
            .child(if saved_keys {
                if english {
                    "✓ Keys saved for this bucket"
                } else {
                    "✓ 此存储桶已保存密钥"
                }
            } else if english {
                "Keys not saved yet for this bucket"
            } else {
                "当前存储桶尚未保存密钥"
            });
        dialog = dialog
            .child(
                div()
                    .flex()
                    .gap(px(12.0))
                    .child(field(bucket_label, &form.bucket).flex_1())
                    .child(field("settings.s3_region", &form.region).w(px(150.0)))
                    .child(field("settings.s3_prefix", &form.prefix).w(px(148.0))),
            )
            .child(
                field(url_label, &form.public_base_url).child(
                    div()
                        .w_full()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(Palette::hsla(pal.muted))
                        .child(hint),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(Palette::hsla(pal.border))
                    .child(key_badge)
                    .child(
                        div()
                            .flex()
                            .gap(px(12.0))
                            .child(field(access, &form.access).flex_1())
                            .child(field(secret, &form.secret).flex_1()),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(Palette::hsla(pal.muted))
                            .child(format!("{} {}", t("settings.s3_keep"), storage)),
                    ),
            );
        if let Some((tone, text)) = &form.notice {
            dialog = dialog.footer_action(UiInlineNotice::new(*tone, text.clone(), pal));
        }
        if form.can_remove(&self.prefs.s3, cx) {
            dialog = dialog.footer_action(
                UiButton::new("s3-remove-keys", t("settings.s3_remove_keys"), pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, w, cx| wb.confirm_s3_removal(true, w, cx))),
            );
        }
        dialog
            .footer_action(
                UiButton::new(
                    "s3-test-conn",
                    if english {
                        "Test Connection"
                    } else {
                        "测试连接"
                    },
                    pal,
                )
                .tone(ButtonTone::Secondary)
                .disabled(form.testing)
                .on_click(cx.listener(|wb, _, _, cx| wb.test_s3_connection(cx))),
            )
            .footer_action(
                UiButton::new("s3-cancel", t("dialogs.cancel"), pal)
                    .on_click(cx.listener(|wb, _, w, cx| wb.close_s3_form(w, cx))),
            )
            .footer_action(
                UiButton::new("s3-save", t("dialogs.save"), pal)
                    .tone(ButtonTone::Primary)
                    .on_click(cx.listener(|wb, _, w, cx| wb.apply_s3_form(w, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_services_starts_with_fresh_fields() {
        let saved = S3Settings {
            endpoint: "https://s3.example.org".into(),
            bucket: "photos".into(),
            public_base_url: "https://cdn.example.org".into(),
            prefix: "other".into(),
            ..Default::default()
        };
        for provider in [StorageProvider::TencentCos, StorageProvider::AliyunOss] {
            let draft = provider_settings(&saved, provider);
            assert_eq!(draft.provider, provider);
            assert!(draft.endpoint.is_empty() && draft.public_base_url.is_empty());
            assert!(draft.bucket.is_empty() && draft.region.is_empty());
            assert_eq!(draft.prefix, "images");
            assert_eq!(
                provider_settings(&draft, StorageProvider::S3),
                S3Settings::default()
            );
        }
        assert_eq!(provider_settings(&saved, StorageProvider::S3), saved);
    }
}
