//! Only explicit image drops and bitmap pastes can initiate an upload.
//! Opening a document, restoring a session or pasting text never starts one.

use super::s3_config::SessionKeys;
use super::*;
use crate::desktop::{media::MAX_IMAGE_BYTES, s3};
use crate::preferences::S3Settings;
use crate::preferences::{ImageDestination, StorageProvider};
use gpui_kit::EntityId;
use std::collections::VecDeque;
use std::io::Read;
use std::sync::Arc;

type Links = Vec<(String, String)>;

// Pending requests keep the original clipboard data, never the credentials.
// Bound the number of outstanding screenshots even when the network stalls.
const MAX_PENDING_SCREENSHOTS: usize = 5;

#[derive(Default)]
pub(super) struct ImageDrops {
    pub(super) keys: SessionKeys,
    active: Option<UploadProgress>,
    waiting: VecDeque<(S3Settings, DroppedImages)>,
    ready: VecDeque<DroppedImages>,
}

struct UploadProgress {
    completed: usize,
    total: usize,
    pasted: bool,
}

impl ImageDrops {
    fn screenshot_slots_full(&self) -> bool {
        let active = usize::from(self.active.as_ref().is_some_and(|p| p.pasted));
        let waiting = self.waiting.iter().filter(|(_, r)| r.pasted).count();
        let retained = self
            .ready
            .iter()
            .filter(|r| r.pasted && r.failed() > 0)
            .count();
        active + waiting + retained >= MAX_PENDING_SCREENSHOTS
    }

    // Consecutive pastes at an unchanged caret may advance together. Never
    // rebase a request across a user edit, tab change, or a different selection.
    fn advance_queue(&mut self, before: InsertPoint, after: InsertPoint) {
        for (_, request) in &mut self.waiting {
            if request.target == before {
                request.target = after;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct InsertPoint {
    owner: EntityId,
    revision: u64,
    prose_revision: Option<u64>,
    selection: (usize, usize),
}

impl InsertPoint {
    fn current(wb: &Workbench, cx: &App) -> Option<Self> {
        let tab = wb.tabs.get(wb.active_tab)?;
        let writer = tab.writer.read(cx);
        if writer.read_only
            || writer.prose.preedit().is_some()
            || writer.editor.marked_range().is_some()
        {
            return None;
        }
        let (prose_revision, selection) = if writer.is_prose_mode() {
            let sel = writer.prose.selection();
            (Some(writer.prose.revision()), (sel.anchor(), sel.head()))
        } else {
            let sel = writer.editor.selection();
            (None, (sel.anchor, sel.head))
        };
        Some(Self {
            owner: tab.writer.entity_id(),
            revision: writer.editor.document.revision(),
            prose_revision,
            selection,
        })
    }
}

// Keep one slot per input in the original order. A successful PUT replaces
// only that slot, so retry and local fallback cannot upload an image twice.
#[derive(Clone, PartialEq)]
enum ImageItem {
    File(PathBuf),
    Clipboard(Arc<ImagePayload>),
    Uploaded(String, String),
}

impl ImageItem {
    fn upload(
        &self,
        english: bool,
        send: impl FnOnce(&ImagePayload) -> Result<String, String>,
    ) -> Result<Self, String> {
        let owned;
        let payload = match self {
            Self::File(path) => {
                owned = load_image(path, true, english)?;
                &owned
            }
            Self::Clipboard(payload) => payload.as_ref(),
            Self::Uploaded(..) => return Ok(self.clone()),
        };
        send(payload).map(|url| Self::Uploaded(payload.alt.clone(), url))
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct DroppedImages {
    target: InsertPoint,
    items: Vec<ImageItem>,
    pasted: bool,
    error: Option<String>,
}

impl DroppedImages {
    fn files(target: InsertPoint, paths: &[PathBuf]) -> Self {
        Self {
            target,
            items: paths.iter().cloned().map(ImageItem::File).collect(),
            pasted: false,
            error: None,
        }
    }

    fn clipboard(target: InsertPoint, payload: Arc<ImagePayload>) -> Self {
        Self {
            target,
            items: vec![ImageItem::Clipboard(payload)],
            pasted: true,
            error: None,
        }
    }

    fn too_large(&self) -> bool {
        matches!(self.items.as_slice(), [ImageItem::Clipboard(image)] if image.bytes.len() > MAX_IMAGE_BYTES)
    }

    fn failed(&self) -> usize {
        self.items
            .iter()
            .filter(|i| !matches!(i, ImageItem::Uploaded(..)))
            .count()
    }

    fn record(&mut self, index: usize, result: Result<ImageItem, String>) {
        match result {
            Ok(done) => self.items[index] = done,
            Err(error) => {
                self.error.get_or_insert_with(|| {
                    if let ImageItem::File(path) = &self.items[index]
                        && let Some(name) = path.file_name()
                    {
                        format!("{} · {error}", name.to_string_lossy())
                    } else {
                        error
                    }
                });
            }
        }
    }

    fn can_auto_insert(&self, current: Option<InsertPoint>) -> bool {
        !self.items.is_empty() && self.failed() == 0 && current == Some(self.target)
    }

    fn links(&self) -> Links {
        self.items
            .iter()
            .filter_map(|item| match item {
                ImageItem::Uploaded(alt, url) => Some((alt.clone(), url.clone())),
                _ => None,
            })
            .collect()
    }

    fn insert(&self, writer: &mut Writer, window: &mut Window, cx: &mut Context<Writer>) -> bool {
        if self.pasted
            && let [ImageItem::Uploaded(alt, url)] = self.items.as_slice()
        {
            writer.insert_image_markdown(alt, url, window, cx)
        } else {
            writer.insert_dropped_images(&self.links(), window, cx)
        }
    }
}

fn label(english: bool, zh: &'static str, en: &'static str) -> &'static str {
    if english { en } else { zh }
}

fn load_image(path: &Path, remote: bool, english: bool) -> Result<ImagePayload, String> {
    let invalid = label(
        english,
        "无法读取图片或格式不受支持。",
        "Unreadable or unsupported image.",
    );
    let mut file = std::fs::File::open(path).map_err(|_| invalid)?;
    let metadata = file.metadata().map_err(|_| invalid)?;
    if !metadata.is_file() {
        return Err(invalid.into());
    }
    // Reject oversized or mislabeled files before reading their full contents.
    let limit = if remote {
        MAX_IMAGE_BYTES
    } else {
        128 * 1024 * 1024
    };
    let too_large = if remote {
        label(
            english,
            "每张上传图片不能超过 20 MiB。",
            "Each image must be at most 20 MiB.",
        )
    } else {
        label(
            english,
            "本地图片不能超过 128 MiB。",
            "Local images must be at most 128 MiB.",
        )
    };
    if metadata.len() > limit as u64 {
        return Err(too_large.into());
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(512)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid)?;
    let format = MediaFormat::sniff(&bytes, None).ok_or(invalid)?;
    file.take((limit + 1 - bytes.len()) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid)?;
    if bytes.len() > limit {
        return Err(too_large.into());
    }
    let alt = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("image")
        .to_owned();
    Ok(ImagePayload {
        bytes,
        format,
        alt,
        original_name: None,
    })
}

fn is_image_batch(paths: &[PathBuf]) -> bool {
    !paths.is_empty() && paths.iter().all(|p| is_image_path(p) && !p.is_dir())
}

fn paste_destination(
    preferred: ImageDestination,
    configured: impl FnOnce() -> bool,
) -> ImageDestination {
    if preferred != ImageDestination::Local && configured() {
        preferred
    } else {
        ImageDestination::Local
    }
}

impl Workbench {
    // File picker and Explorer clipboard files always stay local. Use the
    // same validation as drops, with one undo entry for a whole batch.
    pub(super) fn handle_paste_image_files(
        &mut self,
        paths: Vec<PathBuf>,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = InsertPoint::current(self, cx).filter(|t| t.owner == owner) else {
            return;
        };
        if !self.can_open_external_paths() || paths.is_empty() {
            return;
        }
        if let [path] = paths.as_slice() {
            match load_image(path, false, self.prefs.language.is_english()) {
                Ok(payload) => {
                    self.save_pasted_image_locally(&payload, owner, window, cx);
                }
                Err(error) => self.show_toast(FeedbackTone::Error, error, cx),
            }
        } else {
            self.save_dropped_images(&DroppedImages::files(target, &paths), window, cx);
        }
    }

    pub(super) fn handle_paste_image_payload(
        &mut self,
        payload: Arc<ImagePayload>,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open_external_paths() {
            return;
        }
        let Some(target) = InsertPoint::current(self, cx).filter(|t| t.owner == owner) else {
            return;
        };
        let preferred = self.prefs.image_destination;
        let en = self.prefs.language.is_english();
        let destination = paste_destination(preferred, || {
            s3::validate(&self.prefs.s3, en).is_ok() && self.s3_keys(&self.prefs.s3).is_ok()
        });
        if destination == ImageDestination::Local {
            if preferred == ImageDestination::Remote {
                self.show_toast(
                    FeedbackTone::Warning,
                    label(
                        en,
                        "远程存储尚未配置完整，截图将保存到本地。",
                        "Remote storage is not configured. Saving this image locally.",
                    ),
                    cx,
                );
            }
            self.save_pasted_image_locally(&payload, owner, window, cx);
            return;
        }
        self.route_images(
            DroppedImages::clipboard(target, payload),
            destination,
            window,
            cx,
        );
    }

    pub(super) fn drop_in_editor(
        &mut self,
        owner: EntityId,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !is_image_batch(paths) {
            // A mixed drop opens its documents and folders. Never upload a
            // file implicitly just because it was next to a document.
            let documents = paths
                .iter()
                .filter(|p| !is_image_path(p) || p.is_dir())
                .cloned()
                .collect();
            self.open_external_paths(documents, window, cx);
            return;
        }
        let en = self.prefs.language.is_english();
        let Some(target) = InsertPoint::current(self, cx).filter(|t| t.owner == owner) else {
            self.show_toast(
                FeedbackTone::Warning,
                label(
                    en,
                    "请先切换到编辑模式并结束输入法组字。",
                    "Switch to editing mode and finish composing text first.",
                ),
                cx,
            );
            return;
        };
        self.route_images(
            DroppedImages::files(target, paths),
            self.prefs.image_destination,
            window,
            cx,
        );
    }

    fn route_images(
        &mut self,
        request: DroppedImages,
        destination: ImageDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match destination {
            ImageDestination::Ask => {
                self.overlay = OverlayKind::ImageDrop(Rc::new(request));
                cx.notify();
            }
            ImageDestination::Local => {
                self.save_dropped_images(&request, window, cx);
            }
            ImageDestination::Remote => self.upload_dropped_images(request, window, cx),
        }
    }

    fn save_dropped_images(
        &mut self,
        request: &DroppedImages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if InsertPoint::current(self, cx) != Some(request.target) {
            return false;
        }
        if let [ImageItem::Clipboard(payload)] = request.items.as_slice() {
            return self.save_pasted_image_locally(payload, request.target.owner, window, cx);
        }
        let en = self.prefs.language.is_english();
        let path = self.tabs[self.active_tab].path.clone();
        let mut pending = Vec::new();
        let mut links = Vec::new();
        let mut first_error = None;
        for item in &request.items {
            let file = match item {
                ImageItem::Uploaded(alt, url) => {
                    links.push((alt.clone(), url.clone()));
                    continue;
                }
                ImageItem::File(path) => path,
                ImageItem::Clipboard(_) => unreachable!("clipboard is a single image"),
            };
            let result = load_image(file, false, en).and_then(|payload| {
                let rel = self
                    .save_image_payload_for_tab(path.as_deref(), &payload.bytes, payload.format)
                    .map_err(|e| e.to_string())?;
                let url = crate::export::encode_url_path(&rel);
                if path.is_none() {
                    pending.push(rel);
                }
                links.push((payload.alt, url));
                Ok(())
            });
            if let Err(e) = result {
                first_error.get_or_insert(e);
            }
        }

        let inserted = !links.is_empty()
            && self.tabs[self.active_tab].writer.update(cx, |w, cx| {
                if w.insert_dropped_images(&links, window, cx) {
                    w.draft_assets.extend(pending);
                    true
                } else {
                    false
                }
            });
        if !inserted && first_error.is_none() {
            first_error = Some(
                label(
                    en,
                    "图片已保存，但当前选区无法插入图片。",
                    "Images saved, but they could not be inserted here.",
                )
                .to_owned(),
            );
        }
        if let Some(error) = first_error {
            self.show_toast(FeedbackTone::Error, error, cx);
        }
        inserted
    }

    fn upload_dropped_images(
        &mut self,
        mut request: DroppedImages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let en = self.prefs.language.is_english();
        let settings = self.prefs.s3.clone();
        if let Err(error) = s3::validate(&settings, en) {
            request.error = Some(error);
            self.overlay = OverlayKind::ImageDrop(Rc::new(request));
            cx.notify();
            return;
        }
        // Do not turn a blocked upload into a silent local copy.
        if request.too_large() || (request.pasted && self.image_drops.screenshot_slots_full()) {
            self.overlay = OverlayKind::ImageDrop(Rc::new(request));
            cx.notify();
            return;
        }
        request.error = None;
        self.image_drops.waiting.push_back((settings, request));
        self.start_next_upload(window, cx);
        cx.notify();
    }

    fn start_next_upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_drops.active.is_some() {
            return;
        }
        let en = self.prefs.language.is_english();
        while let Some((settings, mut request)) = self.image_drops.waiting.pop_front() {
            // Only start a queued upload against the original destination. A
            // change or key removal while waiting must not redirect an image.
            let credentials = if settings == self.prefs.s3 {
                self.s3_keys(&settings)
            } else {
                Err(label(
                    en,
                    "存储配置已更改，请确认后重试。",
                    "Storage settings changed. Review them before retrying.",
                )
                .into())
            };
            let (access, secret) = match credentials {
                Ok(pair) => pair,
                Err(error) => {
                    request.error = Some(error);
                    self.image_drops.ready.push_back(request);
                    self.show_toast(
                        FeedbackTone::Warning,
                        label(
                            en,
                            "请点击「上传结果」检查存储配置或改存本地。",
                            "Open Upload results to review storage settings or save locally.",
                        ),
                        cx,
                    );
                    continue;
                }
            };
            self.image_drops.active = Some(UploadProgress {
                completed: 0,
                total: request.failed(),
                pasted: request.pasted,
            });
            let cache = self.image_cache.clone();
            cx.spawn_in(window, async move |this, cx| {
                let storage = Arc::new((settings, access, secret));
                for index in 0..request.items.len() {
                    if matches!(request.items[index], ImageItem::Uploaded(..)) {
                        continue;
                    }
                    let item = request.items[index].clone();
                    let cache = cache.clone();
                    let storage = storage.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            item.upload(en, |image| {
                                let (settings, access, secret) = storage.as_ref();
                                let url = s3::upload(settings, access, secret, image, en)?;
                                cache.remember_upload(&url, image);
                                Ok(url)
                            })
                        })
                        .await;
                    request.record(index, result);
                    // Resolve the weak window/entity between files. Closing a
                    // window must stop the rest of its batch.
                    if cx
                        .update(|_, cx| {
                            this.update(cx, |wb, cx| {
                                if let Some(progress) = &mut wb.image_drops.active {
                                    progress.completed += 1;
                                    cx.notify();
                                }
                            })
                            .is_ok()
                        })
                        .ok()
                        != Some(true)
                    {
                        return;
                    }
                }
                let _ = cx.update(|window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.finish_image_upload(request, window, cx);
                        wb.start_next_upload(window, cx);
                    });
                });
            })
            .detach();
            return;
        }
    }

    fn finish_image_upload(
        &mut self,
        result: DroppedImages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.image_drops.active = None;
        let en = self.prefs.language.is_english();
        let target = result.target;
        let still_editing = self.overlay == OverlayKind::None
            && !self.save_prompt_open
            && !self.find.open
            && self.pending_open.is_none()
            && window.is_window_active()
            && self
                .tabs
                .get(self.active_tab)
                .is_some_and(|tab| tab.writer.read(cx).focus_handle_clone().is_focused(window));
        let current = still_editing
            .then(|| InsertPoint::current(self, cx))
            .flatten();

        if result.can_auto_insert(current)
            && !self.image_drops.ready.iter().any(|r| r.target == target)
            && self.tabs[self.active_tab]
                .writer
                .update(cx, |w, cx| result.insert(w, window, cx))
        {
            if let Some(after) = InsertPoint::current(self, cx) {
                self.image_drops.advance_queue(target, after);
            }
            if self.image_drops.waiting.is_empty() {
                self.show_toast(
                    FeedbackTone::Success,
                    label(en, "图片已上传并插入。", "Images uploaded and inserted."),
                    cx,
                );
            }
        } else {
            // Even a complete failure must retain the captured bitmap if the
            // user has switched tabs or changed the clipboard.
            let failed = result.failed() > 0;
            self.image_drops.ready.push_back(result);
            if failed {
                self.show_toast(
                    FeedbackTone::Warning,
                    label(
                        en,
                        "有图片未上传。点击「上传结果」重试或改存本地。",
                        "Some uploads failed. Open Upload results to retry or save locally.",
                    ),
                    cx,
                );
            } else {
                self.show_toast(
                    FeedbackTone::Info,
                    label(
                        en,
                        "请点击状态栏的「上传结果」插入或复制链接。",
                        "Use Upload results in the status bar to insert or copy links.",
                    ),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn dismiss_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = OverlayKind::None;
        self.focus_tab(self.active_tab, window, cx);
        cx.notify();
    }

    pub(super) fn render_drop_choice(
        &self,
        request: Rc<DroppedImages>,
        pal: Palette,
        cx: &Context<Self>,
    ) -> UiDialog {
        let en = self.prefs.language.is_english();
        let total = request.items.len();
        let full = request.pasted && self.image_drops.screenshot_slots_full();
        let service = match self.prefs.s3.provider {
            StorageProvider::S3 => "S3",
            StorageProvider::TencentCos => "COS",
            StorageProvider::AliyunOss => "OSS",
        };
        let bucket = &self.prefs.s3.bucket;
        let needs_config = s3::validate(&self.prefs.s3, en).is_err();
        let hint = if request.too_large() {
            label(
                en,
                "截图超过 20 MiB。请保存到本地，或压缩后再上传。",
                "This screenshot exceeds 20 MiB. Save locally or compress it before uploading.",
            )
            .into()
        } else if full {
            label(
                en,
                "待处理的截图较多，请先处理上传结果或将这张截图保存到本地。",
                "Several screenshots are pending. Review upload results or save this one locally.",
            )
            .into()
        } else if needs_config {
            label(
                en,
                "可以先保存到本地，或配置云存储后再选择上传。",
                "Save locally, or configure cloud storage before uploading.",
            )
            .into()
        } else if en {
            format!(
                "Upload to {bucket} and insert HTTPS links, or keep the images alongside this document."
            )
        } else {
            format!("上传到存储桶「{bucket}」并插入 HTTPS 链接，或将图片保存在文稿旁。")
        };
        let title = if request.pasted {
            label(en, "保存剪贴板图片", "Save clipboard image").to_string()
        } else if en {
            format!("Save {total} image(s)")
        } else {
            format!("保存 {total} 张图片")
        };
        let entity = cx.entity();
        let local = request.clone();
        let mut dialog = UiDialog::new("drop-images", title, pal)
            .on_dismiss(move |w, c| entity.update(c, |wb, c| wb.dismiss_drop(w, c)))
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(rgb(pal.ink))
                    .child(hint),
            );
        if needs_config && let Some(error) = &request.error {
            dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Error, error.clone(), pal));
        }
        dialog
            .footer_action(
                UiButton::new("drop-cancel", label(en, "取消", "Cancel"), pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, w, c| wb.dismiss_drop(w, c))),
            )
            .footer_action(
                UiButton::new("drop-local", label(en, "保存到本地", "Save locally"), pal)
                    .tone(ButtonTone::Primary)
                    .on_click(cx.listener(move |wb, _, w, c| {
                        wb.dismiss_drop(w, c);
                        wb.save_dropped_images(&local, w, c);
                    })),
            )
            .footer_action(
                UiButton::new(
                    "drop-upload",
                    if needs_config {
                        label(en, "配置存储", "Configure storage").to_owned()
                    } else if en {
                        format!("Upload to {service}")
                    } else {
                        format!("上传到 {service}")
                    },
                    pal,
                )
                .disabled(full || request.too_large())
                .tone(ButtonTone::Secondary)
                .on_click(cx.listener(move |wb, _, w, c| {
                    if needs_config {
                        wb.open_s3_config(w, c);
                    } else {
                        wb.dismiss_drop(w, c);
                        wb.upload_dropped_images((*request).clone(), w, c);
                    }
                })),
            )
    }

    pub(super) fn image_upload_status(
        &self,
        pal: Palette,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let en = self.prefs.language.is_english();
        let active = self.image_drops.active.as_ref();
        let pending = self.image_drops.ready.len();
        if active.is_none() && pending == 0 {
            return None;
        }
        let mut status = div().flex().items_center().gap(px(4.));
        if let Some(job) = active {
            let mut progress = label(en, "上传中", "Uploading").to_owned();
            if job.total > 1 {
                progress.push_str(&format!(
                    " {}/{}",
                    (job.completed + 1).min(job.total),
                    job.total
                ));
            } else {
                progress.push('…');
            }
            let queued = self.image_drops.waiting.len();
            if queued > 0 {
                progress.push_str(&format!(" +{queued}"));
            }
            status = status.child(div().text_color(rgb(pal.muted)).child(progress));
        }
        if pending > 0 {
            let caption = label(en, "上传结果", "Upload results");
            status = status.child(
                Button::new("upload-results")
                    .ghost()
                    .h(px(24.))
                    .px(px(8.))
                    .text_color(rgb(pal.accent))
                    .child(format!("{caption} ({pending})"))
                    .on_click(cx.listener(|wb, _, _, cx| {
                        if wb.can_open_external_paths() && !wb.image_drops.ready.is_empty() {
                            wb.overlay = OverlayKind::ImageUploadResult;
                            cx.notify();
                        }
                    })),
            );
        }
        Some(status.into_any_element())
    }

    pub(super) fn render_upload_result(&self, pal: Palette, cx: &Context<Self>) -> UiDialog {
        let en = self.prefs.language.is_english();
        let report = self
            .image_drops
            .ready
            .front()
            .expect("pending upload result");
        let failed = report.failed();
        let count = report.items.len() - failed;
        let title = label(en, "上传结果", "Upload results");
        let hint = if en {
            format!("{count} uploaded · {failed} failed")
        } else {
            format!("已上传 {count} 张，失败 {failed} 张")
        };
        let name = self
            .tabs
            .iter()
            .find(|t| t.writer.entity_id() == report.target.owner)
            .map(|t| {
                if en {
                    format!("From {}", t.title)
                } else {
                    format!("来源文稿　{}", t.title)
                }
            })
            .unwrap_or_else(|| label(en, "原文稿已关闭", "Original document closed").into());
        let entity = cx.entity();
        let mut dialog = UiDialog::new("upload-results-dialog", title, pal)
            .width(580.)
            .on_dismiss(move |w, c| entity.update(c, |wb, c| wb.dismiss_drop(w, c)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(div().text_size(px(14.)).child(hint))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(pal.muted))
                            .child(name),
                    ),
            );

        // Show only cached thumbnails. Reviewing a result must not issue a GET.
        let mut list = div().flex().flex_col().gap(px(6.));
        for item in report.items.iter().take(5) {
            let mut row = div().flex().items_center().gap(px(10.)).text_size(px(13.));
            let text = match item {
                ImageItem::Uploaded(alt, url) => {
                    if let crate::desktop::media::RemoteImageState::Ready(path) =
                        self.image_cache.state(url)
                    {
                        row = row.child(
                            gpui_kit::img(path)
                                .w(px(62.))
                                .h(px(42.))
                                .object_fit(gpui_kit::ObjectFit::Contain)
                                .rounded(px(4.)),
                        );
                    }
                    format!("{alt}   {url}")
                }
                ImageItem::File(path) => path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                ImageItem::Clipboard(payload) => {
                    let size = payload.bytes.len().div_ceil(1024);
                    if en {
                        format!("Clipboard image · {size} KiB")
                    } else {
                        format!("剪贴板图片 · {size} KiB")
                    }
                }
            };
            list = list.child(row.child(div().min_w_0().truncate().child(text)));
        }
        if report.items.len() > 5 {
            list = list.child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(pal.muted))
                    .child(format!("+ {}", report.items.len() - 5)),
            );
        }
        dialog = dialog.child(list);
        let remaining = self.image_drops.ready.len() - 1;
        if remaining > 0 {
            let next = if en {
                format!("Next batch ({remaining} more)")
            } else {
                format!("下一批（另有 {remaining} 批）")
            };
            dialog = dialog.child(
                UiButton::new("upload-next", next, pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, _, c| {
                        if wb.image_drops.ready.len() > 1 {
                            wb.image_drops.ready.rotate_left(1);
                            c.notify();
                        }
                    })),
            );
        }
        if let Some(err) = &report.error {
            dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Warning, err.clone(), pal));
        }
        dialog = dialog.footer_action(
            UiButton::new("upload-dismiss", label(en, "忽略结果", "Discard"), pal)
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(|wb, _, w, c| {
                    wb.image_drops.ready.pop_front();
                    wb.dismiss_drop(w, c);
                })),
        );
        if failed > 0 {
            let bucket = &self.prefs.s3.bucket;
            let hint = if en {
                format!(
                    "Retry only failed items in {bucket}, or save them locally and insert the batch in order."
                )
            } else {
                format!(
                    "仅重试失败项，上传到「{bucket}」。也可将失败项保存到本地，再按原顺序插入整批图片。"
                )
            };
            let configured = s3::validate(&self.prefs.s3, en).is_ok();
            dialog = dialog
                .child(
                    UiButton::new(
                        "upload-config",
                        label(en, "检查云存储配置", "Review storage settings"),
                        pal,
                    )
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, w, c| wb.open_s3_config(w, c))),
                )
                .child(div().text_size(px(13.)).child(if configured {
                    hint
                } else {
                    label(
                        en,
                        "请先配置云存储，或将未上传的图片保存到本地。",
                        "Configure cloud storage or save the remaining images locally.",
                    )
                    .to_owned()
                }))
                .footer_action(
                    UiButton::new("upload-retry", label(en, "重试失败项", "Retry failed"), pal)
                        .tone(ButtonTone::Secondary)
                        .disabled(!configured)
                        .on_click(cx.listener(|wb, _, w, c| {
                            if let Some(request) = wb.image_drops.ready.pop_front() {
                                wb.dismiss_drop(w, c);
                                wb.upload_dropped_images(request, w, c);
                            }
                        })),
                )
                .footer_action(
                    UiButton::new(
                        "upload-local",
                        label(en, "改存本地并插入", "Save locally and insert"),
                        pal,
                    )
                    .tone(ButtonTone::Secondary)
                    .disabled(InsertPoint::current(self, cx).is_none())
                    .on_click(cx.listener(|wb, _, w, c| {
                        if let Some(target) = InsertPoint::current(wb, c)
                            && let Some(mut request) = wb.image_drops.ready.pop_front()
                        {
                            wb.dismiss_drop(w, c);
                            request.target = target;
                            if !wb.save_dropped_images(&request, w, c) {
                                wb.image_drops.ready.push_front(request);
                            }
                        }
                    })),
                );
        }
        if count == 0 {
            return dialog;
        }
        dialog
            .footer_action(
                UiButton::new(
                    "upload-copy",
                    label(en, "复制 Markdown", "Copy Markdown"),
                    pal,
                )
                .tone(ButtonTone::Secondary)
                .on_click(cx.listener(|wb, _, w, c| {
                    if let Some(result) = wb.image_drops.ready.front() {
                        c.write_to_clipboard(ClipboardItem::new_string(
                            Writer::dropped_images_markdown(&result.links()),
                        ));
                    }
                    wb.consume_uploaded_links(w, c);
                })),
            )
            .footer_action(
                UiButton::new(
                    "upload-insert",
                    if failed == 0 {
                        label(en, "插入当前文稿", "Insert here")
                    } else {
                        label(en, "仅插入成功项", "Insert uploaded")
                    },
                    pal,
                )
                .disabled(InsertPoint::current(self, cx).is_none())
                .tone(ButtonTone::Primary)
                .on_click(cx.listener(|wb, _, w, c| {
                    if InsertPoint::current(wb, c).is_some()
                        && let Some(result) = wb.image_drops.ready.front()
                        && let Some(tab) = wb.tabs.get(wb.active_tab)
                        && tab
                            .writer
                            .update(c, |writer, c| result.insert(writer, w, c))
                    {
                        wb.consume_uploaded_links(w, c);
                    }
                })),
            )
    }

    fn consume_uploaded_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut result) = self.image_drops.ready.pop_front() {
            result
                .items
                .retain(|item| !matches!(item, ImageItem::Uploaded(..)));
            if !result.items.is_empty() {
                self.image_drops.ready.push_back(result);
            }
        }
        self.dismiss_drop(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn pastes_require_configuration_and_opt_in() {
        use ImageDestination::*;
        assert_eq!(
            paste_destination(Local, || panic!("unneeded key lookup")),
            Local
        );
        for selected in [Ask, Remote] {
            assert_eq!(paste_destination(selected, || false), Local);
            assert_eq!(paste_destination(selected, || true), selected);
        }
    }

    fn caret() -> InsertPoint {
        InsertPoint {
            owner: EntityId::from(1),
            revision: 5,
            prose_revision: Some(8),
            selection: (42, 42),
        }
    }

    fn screenshot() -> DroppedImages {
        DroppedImages::clipboard(
            caret(),
            Arc::new(ImagePayload {
                bytes: b"\x89PNG\r\n\x1a\n".to_vec(),
                format: MediaFormat::Png,
                alt: "image".into(),
                original_name: None,
            }),
        )
    }

    #[::core::prelude::v1::test]
    fn failed_clipboard_upload_retains_original_until_success() {
        let mut request = screenshot();
        request.record(0, Err("timeout".into()));
        assert_eq!(request.failed(), 1);
        assert!(request.links().is_empty());
        assert_eq!(request.error.as_deref(), Some("timeout"));
        let uploaded = request.items[0].upload(true, |image| {
            assert_eq!(image.bytes, b"\x89PNG\r\n\x1a\n");
            Ok("https://img.example/image.png".to_owned())
        });
        request.record(0, uploaded);
        assert!(request.can_auto_insert(Some(caret())));
        assert_eq!(
            request.links(),
            [(
                "image".to_owned(),
                "https://img.example/image.png".to_owned()
            )]
        );
        let mut drops = ImageDrops::default();
        drops.ready.push_back(request);
        for _ in 0..MAX_PENDING_SCREENSHOTS {
            assert!(!drops.screenshot_slots_full());
            drops.ready.push_back(screenshot());
        }
        assert!(drops.screenshot_slots_full());
    }

    #[::core::prelude::v1::test]
    fn queued_pastes_follow_only_the_exact_caret_that_was_advanced() {
        let mut state = ImageDrops::default();
        let other = InsertPoint {
            owner: EntityId::from(3),
            ..caret()
        };
        for target in [caret(), other, caret()] {
            state.waiting.push_back((
                S3Settings::default(),
                DroppedImages {
                    target,
                    ..screenshot()
                },
            ));
        }
        let after = InsertPoint {
            revision: 6,
            selection: (62, 62),
            ..caret()
        };
        state.advance_queue(caret(), after);
        assert_eq!(
            state
                .waiting
                .iter()
                .map(|(_, job)| job.target)
                .collect::<Vec<_>>(),
            [after, other, after]
        );
    }

    #[::core::prelude::v1::test]
    fn oversized_files_are_rejected_before_upload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.png");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_IMAGE_BYTES as u64 + 1)
            .unwrap();
        assert!(
            load_image(&path, true, true)
                .unwrap_err()
                .contains("20 MiB")
        );
    }

    #[::core::prelude::v1::test]
    fn delayed_upload_requires_the_same_document_mode_content_and_selection() {
        let target = caret();
        let mut report = screenshot();
        assert!(!report.can_auto_insert(Some(target)));
        report.record(
            0,
            Ok(ImageItem::Uploaded(
                "photo".into(),
                "https://img.example/photo.jpg".into(),
            )),
        );
        assert!(report.can_auto_insert(Some(target)));
        assert!(!report.can_auto_insert(None));

        report.items.push(ImageItem::File("missing.png".into()));
        assert!(!report.can_auto_insert(Some(target)));
    }

    #[::core::prelude::v1::test]
    fn only_an_explicit_batch_of_images_can_upload() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("a.png");
        let folder = dir.path().join("dir.JPG");
        std::fs::create_dir(&folder).unwrap();
        assert!(!is_image_batch(&[]));
        assert!(!is_image_batch(&[png.clone(), folder]));
        assert!(!is_image_batch(&[png.clone(), dir.path().join("a.md")]));
        assert!(is_image_batch(&[png, dir.path().join("photo.JPEG")]));
    }

    #[::core::prelude::v1::test]
    fn invalid_images_are_not_sent_and_successful_links_keep_drop_order() {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = ["a.png", "fake.png", "err.png", "b.png"]
            .map(|p| dir.path().join(p))
            .into();
        for p in &paths {
            std::fs::write(p, b"\x89PNG\r\n\x1a\n").unwrap();
        }
        std::fs::write(&paths[1], b"not an image").unwrap();

        let mut report = DroppedImages::files(caret(), &paths);
        let mut sent = Vec::new();
        for attempt in 0..2 {
            for i in 0..report.items.len() {
                let response = report.items[i].upload(true, |payload| {
                    sent.push(payload.alt.clone());
                    if payload.alt == "err" && attempt == 0 {
                        return Err("upload failed".into());
                    }
                    Ok(format!("https://img.example/{}", payload.alt))
                });
                report.record(i, response);
            }
            if attempt == 0 {
                assert_eq!(sent, ["a", "err", "b"]);
                assert_eq!(report.failed(), 2);
                assert_eq!(report.links()[1].0, "b");
                std::fs::copy(&paths[0], &paths[1]).unwrap();
            }
        }
        assert_eq!(sent, ["a", "err", "b", "fake", "err"]);
        assert_eq!(
            report
                .links()
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["a", "fake", "err", "b"]
        );
        assert_eq!(report.failed(), 0);
    }
}
