//! Only explicit image drops and bitmap pastes can initiate an upload.
//! Opening a document, restoring a session or pasting text never starts one.

use super::image_tools::{MAX_SOURCE_BYTES, UploadOptions};
use super::s3_config::SessionKeys;
use super::*;
use crate::desktop::{media::MAX_IMAGE_BYTES, s3, writer::UploadAnchor};
use crate::preferences::S3Settings;
use crate::preferences::{ImageDestination, StorageProvider};
use gpui_kit::EntityId;
use std::collections::VecDeque;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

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
    stopped: Arc<AtomicBool>,
}

impl ImageDrops {
    pub(super) fn has_pending(&self) -> bool {
        self.active.is_some() || !self.waiting.is_empty() || !self.ready.is_empty()
    }

    pub(super) fn discard_pending(&mut self) {
        if let Some(job) = self.active.take() {
            job.stopped.store(true, Ordering::Release);
        }
        self.waiting.clear();
        self.ready.clear();
    }

    // An in-flight PUT may still complete. Keep its link, but require explicit
    // review of every remaining item before using different credentials.
    pub(super) fn storage_changed(&mut self, english: bool) {
        if let Some(job) = &self.active {
            job.stopped.store(true, Ordering::Release);
        }
        for (_, mut request) in self.waiting.drain(..) {
            request.anchor = None;
            request.error = Some(storage_changed_message(english).into());
            self.ready.push_back(request);
        }
    }

    fn owns_upload(&self, token: &Arc<AtomicBool>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(&job.stopped, token))
    }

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

    // Consecutive pastes at an unchanged caret may advance together. If
    // typing moved the caret, another insertion at the same old gap could
    // reverse their order. Leave the later batch for review in that case.
    fn advance_queue(&mut self, before: InsertPoint, after: Option<InsertPoint>) {
        for (_, request) in &mut self.waiting {
            if request.target == before {
                if let Some(after) = after {
                    request.target = after;
                }
                request.anchor = None;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct InsertPoint {
    owner: EntityId,
    revision: u64,
    edit_epoch: u64,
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
            edit_epoch: writer.edit_epoch,
            prose_revision,
            selection,
        })
    }
}

// A queued path may be reused for another screenshot. Capture metadata at
// drop time, keeping the memory cost independent of the image size.
#[derive(Clone, Copy, PartialEq, Eq)]
struct FileVersion {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: u64,
}

impl FileVersion {
    fn read(metadata: &std::fs::Metadata) -> Option<Self> {
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok()?,
            created: metadata.created().ok(),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(metadata),
        })
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct ImageFile {
    path: PathBuf,
    version: Option<FileVersion>,
}

impl ImageFile {
    pub(super) fn capture(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            version: path.metadata().ok().and_then(|m| FileVersion::read(&m)),
        }
    }
}

// Keep one slot per input in the original order. A successful PUT replaces
// only that slot, so retry and local fallback cannot upload an image twice.
#[derive(Clone, PartialEq)]
enum ImageItem {
    File(ImageFile),
    Clipboard(Arc<ImagePayload>),
    Uploaded(String, String),
}

impl ImageItem {
    fn resolve_link(
        &self,
        remote: bool,
        english: bool,
        save: impl FnOnce(&ImagePayload) -> Result<String, String>,
    ) -> Result<(String, String), String> {
        let owned;
        let payload = match self {
            Self::File(file) => {
                owned = load_image(file, remote, english)?;
                &owned
            }
            Self::Clipboard(payload) => payload.as_ref(),
            Self::Uploaded(alt, url) => return Ok((alt.clone(), url.clone())),
        };
        save(payload).map(|url| (payload.alt.clone(), url))
    }

    fn upload(
        &self,
        english: bool,
        options: UploadOptions,
        send: impl FnOnce(&ImagePayload) -> Result<String, String>,
    ) -> Result<Self, String> {
        // With optimization enabled, bound the input as for local editing and
        // enforce the upload limit on the actual outgoing bytes.
        self.resolve_link(!options.enabled(), english, |payload| {
            let prepared = options.prepare(payload, english)?;
            send(&prepared)
        })
        .map(|(alt, url)| Self::Uploaded(alt, url))
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct DroppedImages {
    target: InsertPoint,
    items: Vec<ImageItem>,
    pasted: bool,
    error: Option<String>,
    upload_options: UploadOptions,
    anchor: Option<UploadAnchor>,
}

impl DroppedImages {
    fn files(target: InsertPoint, paths: &[PathBuf]) -> Self {
        Self {
            target,
            items: paths
                .iter()
                .map(|p| ImageItem::File(ImageFile::capture(p)))
                .collect(),
            pasted: false,
            error: None,
            upload_options: UploadOptions::default(),
            anchor: None,
        }
    }

    fn clipboard(target: InsertPoint, payload: Arc<ImagePayload>) -> Self {
        Self {
            target,
            items: vec![ImageItem::Clipboard(payload)],
            pasted: true,
            error: None,
            upload_options: UploadOptions::default(),
            anchor: None,
        }
    }

    fn too_large(&self, options: UploadOptions) -> bool {
        let limit = if options.enabled() {
            MAX_SOURCE_BYTES
        } else {
            MAX_IMAGE_BYTES
        };
        matches!(self.items.as_slice(), [ImageItem::Clipboard(image)] if image.bytes.len() > limit)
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
                    if let ImageItem::File(file) = &self.items[index]
                        && let Some(name) = file.path.file_name()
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

    fn can_use_anchor(&self, current: Option<InsertPoint>) -> bool {
        self.anchor.is_some()
            && !self.items.is_empty()
            && self.failed() == 0
            && current.is_some_and(|point| {
                point.owner == self.target.owner
                    && point.edit_epoch == self.target.edit_epoch
                    && point.selection.0 == point.selection.1
                    && point.revision != self.target.revision
                    && point.prose_revision.is_some() == self.target.prose_revision.is_some()
            })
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

    fn local_links(
        &self,
        english: bool,
        mut save: impl FnMut(&ImagePayload) -> Result<String, String>,
    ) -> (Links, Self) {
        let mut links = Vec::new();
        let mut failed = Self {
            target: self.target,
            items: Vec::new(),
            pasted: self.pasted,
            error: None,
            upload_options: self.upload_options,
            anchor: None,
        };
        for item in &self.items {
            match item.resolve_link(false, english, &mut save) {
                Ok(link) => links.push(link),
                Err(error) => {
                    failed.items.push(item.clone());
                    failed.record(failed.items.len() - 1, Err(error));
                }
            }
        }
        (links, failed)
    }

    fn inline_at(&self, target: InsertPoint) -> bool {
        // A paste can replace its original selection. Choosing "Insert here"
        // later must not replace text selected in another tab or revision.
        self.pasted && (target == self.target || target.selection.0 == target.selection.1)
    }

    fn insert_links(
        &self,
        links: &[(String, String)],
        target: InsertPoint,
        writer: &mut Writer,
        window: &mut Window,
        cx: &mut Context<Writer>,
    ) -> bool {
        if self.inline_at(target)
            && let [(alt, url)] = links
        {
            writer.insert_image_markdown(alt, url, window, cx)
        } else {
            writer.insert_dropped_images(links, window, cx)
        }
    }
}

fn label(english: bool, zh: &'static str, en: &'static str) -> &'static str {
    if english { en } else { zh }
}

fn storage_changed_message(english: bool) -> &'static str {
    label(
        english,
        "存储配置或密钥已更改，请确认后重试。",
        "Storage settings or keys changed. Review them before retrying.",
    )
}

pub(super) fn load_image(
    source: &ImageFile,
    remote: bool,
    english: bool,
) -> Result<ImagePayload, String> {
    let path = &source.path;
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
    let changed = label(
        english,
        "图片文件已更改，请重新拖入。",
        "Image file changed. Drop it again.",
    );
    let expected = source.version.ok_or(invalid)?;
    if FileVersion::read(&metadata) != Some(expected) {
        return Err(changed.into());
    }
    // Reject oversized or mislabeled files before reading their full contents.
    let limit = if remote {
        MAX_IMAGE_BYTES
    } else {
        MAX_SOURCE_BYTES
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
    file.by_ref()
        .take((limit + 1 - bytes.len()) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid)?;
    if bytes.len() > limit {
        return Err(too_large.into());
    }
    if bytes.len() as u64 != expected.len
        || file.metadata().ok().and_then(|m| FileVersion::read(&m)) != Some(expected)
        || path.metadata().ok().and_then(|m| FileVersion::read(&m)) != Some(expected)
    {
        return Err(changed.into());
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileOrigin {
    Picker,
    Clipboard,
}

impl FileOrigin {
    fn preferred(self, preference: ImageDestination) -> ImageDestination {
        match self {
            // The file picker explicitly promises local insertion, independent
            // of the user's drop and clipboard upload preferences.
            Self::Picker => ImageDestination::Local,
            Self::Clipboard => preference,
        }
    }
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
    // Explorer clipboard files use the configured paste destination. Use the
    // same validation as drops, with one undo entry for a whole batch.
    pub(super) fn insert_image_files(
        &mut self,
        origin: FileOrigin,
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
        let preferred = origin.preferred(self.prefs.image_destination);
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
                        "远程存储尚未配置完整，图片将保存到本地。",
                        "Remote storage is not configured. Saving this image locally.",
                    ),
                    cx,
                );
            }
            if let [path] = paths.as_slice() {
                match load_image(&ImageFile::capture(path), false, en) {
                    Ok(payload) => {
                        self.save_pasted_image_locally(&payload, owner, window, cx);
                    }
                    Err(error) => self.show_toast(FeedbackTone::Error, error, cx),
                }
            } else {
                self.save_dropped_images(&DroppedImages::files(target, &paths), None, window, cx);
            }
            return;
        }
        self.route_images(
            DroppedImages::files(target, &paths),
            destination,
            window,
            cx,
        );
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
        if destination == ImageDestination::Local && preferred == ImageDestination::Remote {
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
                self.save_dropped_images(&request, None, window, cx);
            }
            ImageDestination::Remote => self.upload_dropped_images(request, window, cx),
        }
    }

    fn save_dropped_images(
        &mut self,
        request: &DroppedImages,
        retry_at: Option<InsertPoint>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = retry_at.unwrap_or(request.target);
        if InsertPoint::current(self, cx) != Some(target) {
            let mut retained = request.clone();
            retained.anchor = None;
            retained.error = Some(label(
                self.prefs.language.is_english(),
                "插入位置已改变。请选择可编辑的文稿，再从「上传结果」插入。",
                "The insertion point changed. Choose an editable document, then open Upload results.",
            ).to_owned());
            self.image_drops.ready.push_front(retained);
            self.open_upload_results(cx);
            return;
        }
        let en = self.prefs.language.is_english();
        let path = self.tabs[self.active_tab].path.clone();
        let mut pending = Vec::new();
        let (links, mut failed) = request.local_links(en, |payload| {
            let rel = self
                .save_image_payload_for_tab(path.as_deref(), &payload.bytes, payload.format)
                .map_err(|e| e.to_string())?;
            let url = crate::export::encode_url_path(&rel);
            if path.is_none() {
                pending.push(rel);
            }
            Ok(url)
        });

        let inserted = !links.is_empty()
            && self.tabs[self.active_tab].writer.update(cx, |w, cx| {
                if request.insert_links(&links, target, w, window, cx) {
                    w.draft_assets.extend(pending);
                    true
                } else {
                    false
                }
            });
        if !inserted && !links.is_empty() {
            // The writer rejected the entire transaction. No links were consumed.
            failed.items.clone_from(&request.items);
            failed.error = Some(
                label(
                    en,
                    "图片已保存，但当前选区无法插入图片。",
                    "Images saved, but they could not be inserted here.",
                )
                .to_owned(),
            );
        }
        if let Some(error) = &failed.error {
            self.show_toast(FeedbackTone::Error, error.clone(), cx);
        }
        if failed.items.is_empty() {
            return;
        }
        if retry_at.is_some() {
            self.image_drops.ready.push_front(failed);
        } else {
            // Retain the bitmap if writing the file failed. A partial local
            // batch may already have inserted the successful items.
            failed.target = InsertPoint::current(self, cx).unwrap_or(target);
            self.overlay = OverlayKind::ImageDrop(Rc::new(failed));
        }
        cx.notify();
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
        request.upload_options = UploadOptions::saved(&self.prefs);
        if request.too_large(request.upload_options)
            || (request.pasted && self.image_drops.screenshot_slots_full())
        {
            self.overlay = OverlayKind::ImageDrop(Rc::new(request));
            cx.notify();
            return;
        }
        request.error = None;
        // An unchanged caret can accept a normal paste. With surrounding
        // edits only a surviving, request-owned gap may receive the result.
        request.anchor = if InsertPoint::current(self, cx) == Some(request.target) {
            self.tabs[self.active_tab]
                .writer
                .update(cx, |w, _| w.upload_anchor(request.pasted))
        } else {
            None
        };
        self.image_drops.waiting.push_back((settings, request));
        self.start_next_upload(window, cx);
        cx.notify();
    }

    fn upload_result_hint(&self, failed: bool) -> String {
        let en = self.prefs.language.is_english();
        let mut shortcut = self.format_shortcut_hint("command_palette");
        if shortcut.is_empty() {
            shortcut = tr(self.prefs.language, "menu.command_palette");
        }
        match (en, failed) {
            (true, true) => format!(
                "Upload incomplete. Open Upload results in {shortcut} to retry or save locally."
            ),
            (true, false) => {
                format!("Uploaded. Open Upload results in {shortcut} to insert or copy links.")
            }
            (false, true) => {
                format!("有图片未上传。在 {shortcut} 中搜索「上传结果」可重试或改存本地。")
            }
            (false, false) => {
                format!("图片已上传。在 {shortcut} 中搜索「上传结果」可插入或复制链接。")
            }
        }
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
                Err(storage_changed_message(en).into())
            };
            let (access, secret) = match credentials {
                Ok(pair) => pair,
                Err(error) => {
                    request.anchor = None;
                    request.error = Some(error);
                    self.image_drops.ready.push_back(request);
                    self.show_toast(FeedbackTone::Warning, self.upload_result_hint(true), cx);
                    continue;
                }
            };
            let stopped = Arc::new(AtomicBool::new(false));
            self.image_drops.active = Some(UploadProgress {
                completed: 0,
                total: request.failed(),
                pasted: request.pasted,
                stopped: stopped.clone(),
            });
            let cache = self.image_cache.clone();
            cx.spawn_in(window, async move |this, cx| {
                let storage = Arc::new((settings, access, secret));
                let options = request.upload_options;
                for index in 0..request.items.len() {
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if matches!(request.items[index], ImageItem::Uploaded(..)) {
                        continue;
                    }
                    let item = request.items[index].clone();
                    let cache = cache.clone();
                    let storage = storage.clone();
                    let cancel = stopped.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            item.upload(en, options, |image| {
                                // Credentials may have changed during the file read.
                                if cancel.load(Ordering::Acquire) {
                                    return Err(storage_changed_message(en).into());
                                }
                                let (settings, access, secret) = storage.as_ref();
                                let url = s3::upload(settings, access, secret, image, en)?;
                                if !cancel.load(Ordering::Acquire) {
                                    cache.remember_upload(&url, image);
                                }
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
                                if let Some(progress) = &mut wb.image_drops.active
                                    && Arc::ptr_eq(&progress.stopped, &stopped)
                                {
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
                        if !wb.image_drops.owns_upload(&stopped) {
                            return;
                        }
                        if stopped.load(Ordering::Acquire) && request.failed() > 0 {
                            request.error = Some(storage_changed_message(en).into());
                        }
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
        mut result: DroppedImages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stopped = self
            .image_drops
            .active
            .take()
            .is_some_and(|job| job.stopped.load(Ordering::Acquire));
        let en = self.prefs.language.is_english();
        let target = result.target;
        let still_editing = !stopped
            && self.overlay == OverlayKind::None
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

        let exact = result.can_auto_insert(current);
        let inserted = (exact || result.can_use_anchor(current))
            && !self.image_drops.ready.iter().any(|r| r.target == target)
            && self.tabs[self.active_tab].writer.update(cx, |w, cx| {
                if exact {
                    result.insert_links(&result.links(), target, w, window, cx)
                } else {
                    result.anchor.as_ref().is_some_and(|anchor| {
                        w.finish_anchored_upload(anchor, &result.links(), result.pasted, window, cx)
                    })
                }
            });
        if inserted {
            let after = exact.then(|| InsertPoint::current(self, cx)).flatten();
            self.image_drops.advance_queue(target, after);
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
            result.anchor = None;
            let failed = result.failed() > 0;
            self.image_drops.ready.push_back(result);
            let tone = if failed {
                FeedbackTone::Warning
            } else {
                FeedbackTone::Info
            };
            self.show_toast(tone, self.upload_result_hint(failed), cx);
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
        let options = UploadOptions::saved(&self.prefs);
        let too_large = request.too_large(options);
        let hint = if too_large && options.enabled() {
            label(
                en,
                "原图超过 128 MiB，请先缩小图片。",
                "Source exceeds 128 MiB. Resize it first.",
            )
            .into()
        } else if too_large {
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
            format!("Save {}", en_count(total, "image", "images"))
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
        if let Some(error) = &request.error {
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
                        wb.save_dropped_images(&local, None, w, c);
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
                .disabled(full || too_large)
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

    pub(super) fn has_upload_results(&self) -> bool {
        !self.image_drops.ready.is_empty()
    }

    pub(super) fn open_upload_results(&mut self, cx: &mut Context<Self>) {
        if self.can_open_external_paths() && self.has_upload_results() {
            self.overlay = OverlayKind::ImageUploadResult;
            cx.notify();
        }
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
                    .on_click(cx.listener(|wb, _, _, cx| wb.open_upload_results(cx))),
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
            .width(if failed > 0 && count > 0 { 676. } else { 580. })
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
                ImageItem::File(file) => file
                    .path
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
                            && let Some(request) = wb.image_drops.ready.pop_front()
                        {
                            wb.dismiss_drop(w, c);
                            wb.save_dropped_images(&request, Some(target), w, c);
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
                    if let Some(target) = InsertPoint::current(wb, c)
                        && let Some(result) = wb.image_drops.ready.front()
                        && let Some(tab) = wb.tabs.get(wb.active_tab)
                        && tab.writer.update(c, |writer, c| {
                            result.insert_links(&result.links(), target, writer, w, c)
                        })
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
    fn choosing_files_always_stays_local_even_with_valid_remote_credentials() {
        use ImageDestination::*;
        for preference in [Local, Ask, Remote] {
            let picker = FileOrigin::Picker.preferred(preference);
            assert_eq!(
                paste_destination(picker, || panic!("picker must not read keys")),
                Local
            );
            assert_eq!(FileOrigin::Clipboard.preferred(preference), preference);
        }
    }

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
            edit_epoch: 0,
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
    fn cancelling_exit_restores_the_only_copy_of_the_screenshot() {
        let request = Rc::new(screenshot());
        let mut overlay = OverlayKind::ImageDrop(request.clone());
        assert!(overlay.confirm_pending_images(false, super::super::PendingImageAction::Quit));
        assert!(step_escape_overlay(&mut overlay, &mut None, &mut None));
        assert!(matches!(overlay, OverlayKind::ImageDrop(ref r) if Rc::ptr_eq(r, &request)));
    }

    #[::core::prelude::v1::test]
    fn manual_insertion_never_replaces_an_unrelated_selection() {
        let mut request = screenshot();
        request.target.selection = (11, 1);
        assert!(request.inline_at(request.target));
        let other = InsertPoint {
            owner: EntityId::from(2),
            ..request.target
        };
        assert!(!request.inline_at(other));
        assert!(!request.inline_at(InsertPoint {
            revision: request.target.revision + 1,
            ..request.target
        }));
        assert!(!request.inline_at(InsertPoint {
            selection: (0, 100),
            ..request.target
        }));
        assert!(request.inline_at(InsertPoint {
            selection: (7, 7),
            ..other
        }));
        assert!(!DroppedImages::files(caret(), &[]).inline_at(caret()));
    }

    #[::core::prelude::v1::test]
    fn key_changes_stop_active_work_and_preserve_queued_screenshots_for_review() {
        let stopped = Arc::new(AtomicBool::new(false));
        let mut drops = ImageDrops {
            active: Some(UploadProgress {
                completed: 0,
                total: 2,
                pasted: false,
                stopped: stopped.clone(),
            }),
            ..Default::default()
        };
        assert!(drops.has_pending());
        drops
            .waiting
            .push_back((S3Settings::default(), screenshot()));
        drops.storage_changed(true);
        assert!(stopped.load(Ordering::Acquire));
        assert!(drops.owns_upload(&stopped));
        assert!(drops.waiting.is_empty());
        assert_eq!(drops.ready.len(), 1);
        let retained = drops.ready.front().unwrap();
        assert_eq!(retained.failed(), 1);
        assert!(retained.error.is_some());
        assert!(matches!(retained.items[0], ImageItem::Clipboard(_)));
    }

    #[::core::prelude::v1::test]
    fn discard_rejects_late_results_even_if_another_batch_started() {
        let mut drops = ImageDrops::default();
        assert!(!drops.has_pending());
        drops.ready.push_back(screenshot());
        assert!(drops.has_pending());
        drops.discard_pending();
        drops
            .waiting
            .push_back((S3Settings::default(), screenshot()));
        assert!(drops.has_pending());
        let job = || UploadProgress {
            completed: 0,
            total: 1,
            pasted: true,
            stopped: Arc::new(AtomicBool::new(false)),
        };
        drops.active = Some(job());
        let old = drops.active.as_ref().unwrap().stopped.clone();
        drops.discard_pending();
        assert!(old.load(Ordering::Acquire));
        assert!(!drops.has_pending());
        drops.active = Some(job());
        assert!(!drops.owns_upload(&old));
    }

    #[::core::prelude::v1::test]
    fn partial_local_fallback_only_retains_unsaved_files() {
        let dir = tempfile::tempdir().unwrap();
        let files = ["a.png", "b.png", "c.png"].map(|name| dir.path().join(name));
        for path in &files {
            std::fs::write(path, b"\x89PNG\r\n\x1a\n").unwrap();
        }
        let mut batch = DroppedImages::files(caret(), &files);
        batch.record(
            0,
            Ok(ImageItem::Uploaded(
                "a".into(),
                "https://img.example/a".into(),
            )),
        );
        let (links, retry) = batch.local_links(true, |image| match image.alt.as_str() {
            "b" => Err("disk full".into()),
            "c" => Ok("assets/c.png".into()),
            _ => panic!("already uploaded items must not be saved again"),
        });
        assert_eq!(
            links,
            [
                ("a".to_owned(), "https://img.example/a".to_owned()),
                ("c".to_owned(), "assets/c.png".to_owned())
            ]
        );
        assert_eq!(retry.items.len(), 1);
        assert_eq!(retry.error.as_deref(), Some("b.png · disk full"));
        let (recovered, remaining) = retry.local_links(true, |image| {
            assert_eq!(image.alt, "b");
            Ok("assets/b.png".into())
        });
        assert_eq!(recovered.len(), 1);
        assert!(remaining.items.is_empty());
        assert!(remaining.error.is_none());
    }

    #[::core::prelude::v1::test]
    fn failed_clipboard_upload_retains_original_until_success() {
        let mut request = screenshot();
        request.record(0, Err("timeout".into()));
        assert_eq!(request.failed(), 1);
        assert!(request.links().is_empty());
        assert_eq!(request.error.as_deref(), Some("timeout"));
        let uploaded = request.items[0].upload(true, UploadOptions::default(), |image| {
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
    fn file_and_clipboard_optimization_leave_originals_available_for_local_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("图 [2].png");
        image::RgbaImage::new(12, 8).save(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        let options = UploadOptions {
            webp: true,
            compress: true,
            max_width: 6,
            quality: 0,
        };
        let image = ImagePayload {
            alt: "图 [2]".to_owned(),
            bytes: original.clone(),
            format: MediaFormat::Png,
            original_name: None,
        };
        for item in [
            ImageItem::Clipboard(Arc::new(image)),
            ImageItem::File(ImageFile::capture(&path)),
        ] {
            let failed = item.upload(true, options, |prepared| {
                assert_eq!(prepared.format, MediaFormat::Webp);
                let decoded = image::load_from_memory(&prepared.bytes).unwrap();
                assert_eq!((decoded.width(), decoded.height()), (6, 4));
                Err("offline".into())
            });
            assert!(matches!(failed, Err(err) if err == "offline"));
            let link = item
                .resolve_link(false, true, |local| {
                    assert_eq!(local.bytes, original);
                    assert_eq!(local.format, MediaFormat::Png);
                    Ok("assets/test.png".to_owned())
                })
                .unwrap();
            assert_eq!(link.0, "图 [2]");
            let uploaded = item
                .upload(true, options, |_| {
                    Ok("https://test.example/name.webp".into())
                })
                .unwrap();
            assert!(matches!(&uploaded, ImageItem::Uploaded(alt, _) if alt == "图 [2]"));
            assert!(
                uploaded
                    .upload(true, options, |_| panic!("unexpected second upload"))
                    .is_ok()
            );
        }
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[::core::prelude::v1::test]
    fn invalid_raster_never_reaches_the_sender_and_preserves_the_screenshot() {
        let mut request = screenshot();
        request.upload_options.webp = true;
        let result = request.items[0].upload(true, request.upload_options, |_| {
            panic!("unexpected upload")
        });
        request.record(0, result);
        assert!(request.error.is_some());
        assert_eq!(request.failed(), 1);
        assert!(matches!(&request.items[0], ImageItem::Clipboard(_)));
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
        state.advance_queue(caret(), Some(after));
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
            load_image(&ImageFile::capture(&path), true, true)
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

        report
            .items
            .push(ImageItem::File(ImageFile::capture(Path::new(
                "missing.png",
            ))));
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
    fn changed_file_never_reaches_storage_until_dropped_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latest.png");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nA").unwrap();
        let item = ImageItem::File(ImageFile::capture(&path));
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nB").unwrap();
        // Force a distinct modification time even on coarse clocks.
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
            .unwrap();
        drop(file);
        for remote in [true, false] {
            let err = item
                .resolve_link(remote, true, |_| panic!("wrong image sent"))
                .unwrap_err();
            assert!(err.contains("changed"));
        }
        let fresh = ImageFile::capture(&path);
        assert_eq!(
            load_image(&fresh, true, true).unwrap().bytes,
            b"\x89PNG\r\n\x1a\nB"
        );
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
                let response = report.items[i].upload(true, UploadOptions::default(), |payload| {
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
                // A replacement under the same path is not part of this drop.
                std::fs::copy(&paths[0], &paths[1]).unwrap();
            }
        }
        assert_eq!(sent, ["a", "err", "b", "err"]);
        assert_eq!(
            report
                .links()
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
            ["a", "err", "b"]
        );
        assert_eq!(report.failed(), 1);
    }

    #[::core::prelude::v1::test]
    fn anchored_upload_requires_the_original_editor_mode_and_edit_session() {
        let mut result = screenshot();
        let mut doc = crate::mv_core::document::Document::new("正文");
        result.target.prose_revision = None;
        result.anchor = Some(UploadAnchor::Source(doc.anchor(0).unwrap()));
        let here = InsertPoint {
            revision: 6,
            ..result.target
        };
        assert!(!result.can_use_anchor(Some(here)));
        result.record(
            0,
            Ok(ImageItem::Uploaded(
                "shot".into(),
                "https://cdn.example/1.png".into(),
            )),
        );
        assert!(result.can_use_anchor(Some(here)));
        assert!(!result.can_use_anchor(None)); // read-only, composing, hidden or blocked
        for changed in [
            InsertPoint {
                owner: EntityId::from(2),
                ..here
            },
            InsertPoint {
                selection: (0, 1),
                ..here
            },
            InsertPoint {
                edit_epoch: 1,
                ..here
            },
            InsertPoint {
                prose_revision: Some(42),
                ..here
            },
            InsertPoint {
                selection: (1, 1),
                ..result.target
            },
        ] {
            assert!(!result.can_use_anchor(Some(changed)));
        }
    }
}
