//! Document image tools. Background work only produces image copies and a
//! destination map. One guarded document edit commits the selected batch.

mod cleanup;
mod jobs;
mod lightbox;
mod panel;
mod raster;
mod refs;

use super::*;
use crate::desktop::media::RemoteImageState;
use crate::desktop::ui::{ButtonScale, UiSegmented};
use gpui_kit::{Bounds, EntityId};
pub(super) use raster::{MAX_SOURCE_BYTES, UploadOptions};
use refs::Picture;
use std::collections::BTreeSet;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn tr_image(english: bool, zh: &'static str, en: &'static str) -> &'static str {
    if english { en } else { zh }
}

#[derive(Clone)]
struct Target {
    owner: EntityId,
    revision: u64,
    prose_revision: Option<u64>,
    path: Option<PathBuf>,
    draft_root: PathBuf,
    draft_assets: HashSet<String>,
    source: Arc<str>,
}

impl Target {
    fn current(wb: &Workbench, cx: &App) -> Option<Self> {
        let tab = wb.tabs.get(wb.active_tab)?;
        let writer = tab.writer.read(cx);
        Some(Self {
            owner: tab.writer.entity_id(),
            revision: writer.editor.document.revision(),
            prose_revision: writer.is_prose_mode().then(|| writer.prose.revision()),
            path: tab.path.clone(),
            draft_root: wb.draft_images_dir(),
            draft_assets: writer.draft_assets.iter().cloned().collect(),
            source: Arc::from(writer.markdown_source()),
        })
    }

    fn matches(&self, wb: &Workbench, cx: &App, edit: bool) -> bool {
        let Some(tab) = wb.tabs.get(wb.active_tab) else {
            return false;
        };
        let writer = tab.writer.read(cx);
        self.owner == tab.writer.entity_id()
            && self.path == tab.path
            && self.revision == writer.editor.document.revision()
            && self.prose_revision == writer.is_prose_mode().then(|| writer.prose.revision())
            && (!edit
                || (!writer.read_only
                    && writer.prose.preedit().is_none()
                    && writer.editor.marked_range().is_none()))
    }

    fn unchanged(&self, wb: &Workbench, cx: &App, edit: bool) -> bool {
        self.matches(wb, cx, edit)
            && wb.tabs[wb.active_tab].writer.read(cx).markdown_source() == self.source.as_ref()
    }

    fn base(&self) -> &Path {
        self.path
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or(&self.draft_root)
    }

    fn local_path(&self, url: &str) -> Option<PathBuf> {
        if !refs::local_image(url) {
            return None;
        }
        let path = crate::export::decode_image_path(url);
        let root = if self.draft_assets.contains(&path) {
            self.draft_root.as_path()
        } else {
            self.base()
        };
        // Share the publishing check for device names, directory links and
        // Windows reparse points before following a path from a document.
        crate::export::publish::Document {
            base: Some(root.to_owned()),
            ..Default::default()
        }
        .local_path(url, true)
    }

    fn preview(&self, url: &str, cache: &RemoteImageCache) -> Option<PathBuf> {
        if crate::desktop::media::is_allowed_remote_url(url) {
            match cache.state(url) {
                RemoteImageState::Ready(path) if path.is_file() => Some(path),
                _ => None,
            }
        } else {
            self.local_path(url)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Manage,
    Edit,
    Host,
    Upload,
    Cleanup,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Check,
    Upload,
    Download,
    Migrate,
    Replace,
    Preview,
    Copy,
    Scan,
    Archive,
    Restore,
}

impl Action {
    fn label(self, en: bool) -> &'static str {
        match self {
            Self::Check => tr_image(en, "检查链接", "Check links"),
            Self::Upload => tr_image(en, "上传本地图片", "Upload local images"),
            Self::Download => tr_image(en, "下载到本地", "Download images"),
            Self::Migrate => tr_image(en, "迁移到当前图床", "Migrate to storage"),
            Self::Replace => tr_image(en, "替换地址前缀", "Replace prefix"),
            Self::Preview => tr_image(en, "预览效果", "Preview"),
            Self::Copy => tr_image(en, "另存副本并替换", "Save copies and relink"),
            Self::Scan => tr_image(en, "扫描工作区", "Scan workspace"),
            Self::Archive => tr_image(en, "移入归档", "Archive selected"),
            Self::Restore => tr_image(en, "恢复上次归档", "Restore last batch"),
        }
    }

    fn mutates(self) -> bool {
        matches!(
            self,
            Self::Upload | Self::Download | Self::Migrate | Self::Replace | Self::Copy
        )
    }

    fn applies(self, row: &Picture) -> bool {
        match self {
            Self::Upload => row.local(),
            Self::Download | Self::Migrate | Self::Replace => row.remote(),
            _ => true,
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    X,
    Y,
    Width,
    Height,
    Limit,
    UploadLimit,
    From,
    To,
}

struct Panel {
    target: Target,
    pictures: Arc<Vec<Picture>>,
    fields: Vec<Entity<InputState>>,
    tab: Tab,
    page: usize,
    selected: BTreeSet<usize>,
    messages: Vec<Option<Result<String, String>>>,
    notice: Option<(FeedbackTone, String)>,
    confirm: Option<Action>,
    copy: UploadOptions,
    turns: u8,
    preview: Option<(Arc<Image>, String)>,
    upload: UploadOptions,
    workspace: Option<PathBuf>,
    inventory: Option<cleanup::Inventory>,
    pending: Option<jobs::Batch>,
    crop_drag: Option<((f32, f32), (f32, f32))>,
    crop_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
}

impl Panel {
    fn field(&self, field: Field) -> &Entity<InputState> {
        &self.fields[field as usize]
    }

    fn value(&self, field: Field, cx: &App) -> String {
        self.field(field).read(cx).value().trim().to_owned()
    }

    fn width(&self, field: Field, en: bool, cx: &App) -> Result<u32, String> {
        let input = self.value(field, cx);
        if input.is_empty() {
            return Ok(0);
        }
        input
            .parse::<u32>()
            .ok()
            .filter(|w| *w <= crate::image_size::MAX_IMAGE_WIDTH)
            .ok_or_else(|| {
                tr_image(
                    en,
                    "最大宽度应为 0 至 12000 之间的整数。",
                    "Use a whole number between 0 and 12000 for maximum width.",
                )
                .into()
            })
    }

    fn edit(&self, en: bool, cx: &App) -> Result<raster::Edit, String> {
        let number = |field| -> Result<Option<u32>, String> {
            let text = self.value(field, cx);
            if text.is_empty() {
                return Ok(None);
            }
            text.parse::<u32>().map(Some).map_err(|_| {
                tr_image(
                    en,
                    "请填写非负整数像素。",
                    "Enter whole pixel values of zero or more.",
                )
                .into()
            })
        };
        Ok(raster::Edit {
            crop: raster::Crop {
                x: number(Field::X)?.unwrap_or(0),
                y: number(Field::Y)?.unwrap_or(0),
                width: number(Field::Width)?,
                height: number(Field::Height)?,
            },
            turns: self.turns,
            output: UploadOptions {
                max_width: self.width(Field::Limit, en, cx)?,
                ..self.copy
            },
        })
    }

    fn reset_list(&mut self) {
        self.selected.clear();
        self.page = 0;
        self.preview = None;
        self.confirm = None;
        self.crop_drag = None;
    }
}

struct Running {
    task: Action,
    stop: Arc<AtomicBool>,
    done: usize,
    total: usize,
}

#[derive(Default)]
pub(super) struct ImageTools {
    panel: Option<Panel>,
    viewer: Option<lightbox::Viewer>,
    running: Option<Running>,
    archive: Option<cleanup::Archive>,
}

impl Drop for ImageTools {
    fn drop(&mut self) {
        // A window can disappear between two background operations. In
        // particular, an archive scan must not proceed to moves after that.
        if let Some(job) = &self.running {
            job.stop.store(true, Ordering::Release);
        }
    }
}

impl ImageTools {
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|p| p.fields.iter().any(|field| field.read(cx).is_composing()))
    }
    pub(super) fn input_focused(&self, window: &Window, cx: &App) -> bool {
        self.panel.as_ref().is_some_and(|panel| {
            panel
                .fields
                .iter()
                .any(|field| field.read(cx).focus_handle(cx).is_focused(window))
        })
    }

    pub(super) fn has_pending(&self) -> bool {
        self.running.is_some() || self.panel.as_ref().is_some_and(|p| p.pending.is_some())
    }

    pub(super) fn discard_pending(&mut self) {
        if let Some(job) = self.running.take() {
            job.stop.store(true, Ordering::Release);
        }
        self.panel = None;
    }

    fn owns(&self, token: &Arc<AtomicBool>) -> bool {
        self.running
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(&job.stop, token))
    }

    pub(super) fn stop_uploads(&self) {
        if let Some(job) = &self.running
            && matches!(job.task, Action::Upload | Action::Migrate)
        {
            job.stop.store(true, Ordering::Release);
        }
    }
}

impl Workbench {
    pub(super) fn open_image_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_tools.has_pending() {
            self.overlay = OverlayKind::ImageTools;
            cx.notify();
            return;
        }
        let Some(target) = Target::current(self, cx) else {
            return;
        };
        let (pictures, notice) = match refs::collect(&target.source) {
            Some(pictures) => (pictures, None),
            None => (Vec::new(), Some((FeedbackTone::Error, tr_image(
                self.prefs.language.is_english(),
                "图片引用过多或地址过长，请拆分文稿后重试。",
                "Too many or unusually long image references. Split the document and retry.",
            ).to_owned()))),
        };
        let mut selected = BTreeSet::new();
        if pictures.len() == 1 {
            selected.insert(0);
        }
        let first = pictures
            .iter()
            .find(|p| p.remote())
            .and_then(|p| url::Url::parse(&p.url).ok())
            .map(|url| url.origin().ascii_serialization())
            .unwrap_or_default();
        let upload = UploadOptions::saved(&self.prefs);
        let defaults = [
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            if upload.max_width == 0 {
                String::new()
            } else {
                upload.max_width.to_string()
            },
            first,
            String::new(),
        ];
        let fields = defaults
            .into_iter()
            .map(|text| {
                let field = cx.new(|cx| InputState::new(window, cx).default_value(text));
                cx.subscribe(&field, |wb, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && let Some(panel) = &mut wb.image_tools.panel
                        && panel.fields.contains(&input)
                    {
                        panel.preview = None;
                        panel.confirm = None;
                        panel.notice = None;
                        cx.notify();
                    }
                })
                .detach();
                field
            })
            .collect();
        self.image_tools.panel = Some(Panel {
            target,
            messages: vec![None; pictures.len()],
            pictures: Arc::new(pictures),
            fields,
            tab: Tab::Manage,
            page: 0,
            selected,
            notice,
            confirm: None,
            copy: UploadOptions {
                compress: true,
                ..Default::default()
            },
            turns: 0,
            preview: None,
            upload,
            workspace: self.folder_root.clone(),
            inventory: None,
            pending: None,
            crop_drag: None,
            crop_bounds: Rc::new(std::cell::Cell::new(None)),
        });
        self.overlay = OverlayKind::ImageTools;
        window.focus(&self.wb_focus, cx);
        cx.notify();
    }

    pub(super) fn open_image_tools_for_edit(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_image_tools(window, cx);
        if let Some(panel) = &mut self.image_tools.panel
            && let Some(idx) = panel.pictures.iter().position(|p| p.url == url)
        {
            panel.tab = Tab::Edit;
            panel.selected = BTreeSet::from([idx]);
            panel.page = idx / 5;
            panel.crop_drag = None;
            cx.notify();
        }
    }

    fn apply_crop_pixels(
        &mut self,
        x: Option<u32>,
        y: Option<u32>,
        w: Option<u32>,
        h: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &mut self.image_tools.panel else {
            return;
        };
        let vals = [
            (Field::X, x.map_or_else(String::new, |v| v.to_string())),
            (Field::Y, y.map_or_else(String::new, |v| v.to_string())),
            (Field::Width, w.map_or_else(String::new, |v| v.to_string())),
            (Field::Height, h.map_or_else(String::new, |v| v.to_string())),
        ];
        for (fld, val) in vals {
            let entity = panel.field(fld).clone();
            if entity.read(cx).value() != val {
                entity.update(cx, |input, cx| input.set_value(val, window, cx));
            }
        }
        panel.preview = None;
        panel.confirm = None;
        panel.notice = None;
        cx.notify();
    }

    pub(super) fn dismiss_image_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(job) = &self.image_tools.running {
            job.stop.store(true, Ordering::Release);
        } else if let Some(panel) = &mut self.image_tools.panel
            && (panel.confirm.take().is_some() || panel.pending.is_some())
        {
            // A cancelled, partially completed job may still own the only
            // copy of uploaded links. Require an explicit discard or insert.
        } else {
            self.image_tools.panel = None;
            self.overlay = OverlayKind::None;
            self.focus_tab(self.active_tab, window, cx);
        }
        cx.notify();
    }

    fn image_notice(
        &mut self,
        tone: FeedbackTone,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = &mut self.image_tools.panel {
            p.notice = Some((tone, message.into()));
        }
        cx.notify();
    }

    fn save_image_upload_options(&mut self, cx: &mut Context<Self>) {
        let en = self.prefs.language.is_english();
        let Some(panel) = &self.image_tools.panel else {
            return;
        };
        let width = match panel.width(Field::UploadLimit, en, cx) {
            Ok(width) => width,
            Err(err) => return self.image_notice(FeedbackTone::Error, err, cx),
        };
        self.prefs.upload_compress = panel.upload.compress;
        self.prefs.upload_webp = panel.upload.webp;
        self.prefs.upload_max_width = width;
        self.persist_prefs();
        if let Some(err) = &self.prefs_error {
            self.image_notice(FeedbackTone::Error, err.clone(), cx);
        } else {
            self.image_notice(
                FeedbackTone::Success,
                tr_image(en, "已保存上传选项。", "Upload options saved."),
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_job_cannot_accept_results_after_discard_or_key_changes() {
        let mut tools = ImageTools::default();
        for task in [Action::Upload, Action::Migrate, Action::Check] {
            let token = Arc::new(AtomicBool::new(false));
            tools.running = Some(Running {
                task,
                stop: token.clone(),
                done: 0,
                total: 2,
            });
            assert!(tools.has_pending());
            assert!(tools.owns(&token));
            tools.stop_uploads();
            assert_eq!(token.load(Ordering::Acquire), task != Action::Check);
            tools.discard_pending();
            assert!(token.load(Ordering::Acquire));
            assert!(!tools.has_pending());
            assert!(!tools.owns(&token));
        }
        let token = Arc::new(AtomicBool::new(false));
        tools.running = Some(Running {
            task: Action::Archive,
            stop: token.clone(),
            done: 0,
            total: 1,
        });
        drop(tools);
        assert!(token.load(Ordering::Acquire));
    }

    #[test]
    fn only_relative_doc_assets_and_recorded_draft_assets_can_be_uploaded() {
        let root = tempfile::tempdir().unwrap();
        let draft = tempfile::tempdir().unwrap();
        let saved = root.path().join("a b.png");
        let pending = draft.path().join("pending.png");
        std::fs::write(&saved, b"local").unwrap();
        std::fs::write(&pending, b"pending").unwrap();
        let target = Target {
            owner: EntityId::from(1),
            revision: 1,
            prose_revision: None,
            path: Some(root.path().join("test.md")),
            draft_root: draft.path().to_path_buf(),
            draft_assets: HashSet::from(["pending.png".to_owned()]),
            source: Arc::from(""),
        };
        assert_eq!(target.local_path("a%20b.png"), saved.canonicalize().ok());
        assert_eq!(
            target.local_path("pending.png"),
            pending.canonicalize().ok()
        );
        for url in [
            "../private.png",
            "%2e%2e/private.png",
            "https://example.org/pic.png",
            "file:///C:/private.png",
            "C:secret.png",
            "//files/pic.png",
            "%5c%5cfiles/pic.png",
            "doc.md",
            "data:image/png;base64,abc",
        ] {
            assert!(target.local_path(url).is_none(), "{url}");
        }
    }
}
