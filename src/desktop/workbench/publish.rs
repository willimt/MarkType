//! Publish tools operate on snapshots. The original tabs stay editable and no
//! temporary manuscript ever enters the workspace, recovery log or recent list.
mod dialog;

use super::*;
use crate::export::publish::{
    self as tools, BundleReport, CheckReport, Document, MAX_CHAPTERS, MergedDocument,
};
use serde::{Deserialize, Serialize};
use std::path::Component;
use std::sync::{Arc, Weak};

pub(super) const BOOK_MANIFEST_FILE: &str = ".marktype-book.json";
const MAX_BOOK_MANIFEST_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BookManifest {
    version: u32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    download_remote_images: bool,
    #[serde(default)]
    chapters: Vec<String>,
}

fn serialize_book_manifest(
    base_dir: &Path,
    entries: &[Entry],
    download_remote_images: bool,
    title: String,
) -> Result<(String, usize), String> {
    let norm_base = normalize_workspace_path(base_dir);
    let base_key = crate::preferences::workspace_path_key(&norm_base);
    let base_comps = base_key.components().count();
    let mut chapters = Vec::new();
    let mut skipped = 0usize;
    for entry in entries {
        let Some(path) = entry.path.as_deref() else {
            skipped += 1;
            continue;
        };
        let norm_path = normalize_workspace_path(path);
        let key = crate::preferences::workspace_path_key(&norm_path);
        if !key.starts_with(&base_key) {
            skipped += 1;
            continue;
        }
        let rel = norm_path
            .strip_prefix(&norm_base)
            .map(|r| r.to_path_buf())
            .unwrap_or_else(|_| norm_path.components().skip(base_comps).collect());
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            skipped += 1;
            continue;
        }
        chapters.push(rel_str);
    }
    let manifest = BookManifest {
        version: 1,
        title,
        download_remote_images,
        chapters,
    };
    let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    Ok((json, skipped))
}

fn parse_book_manifest(
    raw: &[u8],
    base_dir: &Path,
    english: bool,
) -> Result<(BookManifest, Vec<PathBuf>, usize), String> {
    if raw.len() > MAX_BOOK_MANIFEST_BYTES {
        return Err(if english {
            "Book manifest exceeds 512 KiB limit."
        } else {
            "书单文件超过 512 KiB 上限。"
        }
        .into());
    }
    let manifest: BookManifest = serde_json::from_slice(raw).map_err(|e| {
        if english {
            format!("Invalid book manifest: {e}")
        } else {
            format!("书单文件格式无效：{e}")
        }
    })?;
    if manifest.version != 1 {
        return Err(if english {
            format!("Unsupported book manifest version: {}", manifest.version)
        } else {
            format!("不支持的书单版本：{}", manifest.version)
        });
    }
    let base_key = crate::preferences::workspace_path_key(base_dir);
    let mut paths = Vec::new();
    let mut skipped = 0usize;
    for raw_rel in &manifest.chapters {
        let rel = raw_rel.trim().replace('\\', "/");
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.contains(':')
            || rel.chars().any(char::is_control)
        {
            skipped += 1;
            continue;
        }
        let mut candidate = base_dir.to_path_buf();
        let mut safe = true;
        for comp in Path::new(&rel).components() {
            match comp {
                Component::CurDir => {}
                Component::Normal(seg) => candidate.push(seg),
                _ => {
                    safe = false;
                    break;
                }
            }
        }
        if !safe
            || !crate::preferences::workspace_path_key(&candidate).starts_with(&base_key)
            || !tools::is_markdown(&candidate)
            || !std::fs::symlink_metadata(&candidate).is_ok_and(|m| m.file_type().is_file())
        {
            skipped += 1;
            continue;
        }
        paths.push(candidate);
    }
    Ok((manifest, paths, skipped))
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Merge,
    Preflight,
    Bundle,
}

#[derive(Clone)]
struct Entry {
    title: String,
    path: Option<PathBuf>,
    tab: Option<usize>,
    folder: Option<PathBuf>,
}

fn folder_containing(tab_path: Option<&Path>, folder_root: Option<&Path>) -> Option<PathBuf> {
    let path = tab_path?;
    let root = folder_root?;
    let key = crate::preferences::workspace_path_key(path);
    let root_key = crate::preferences::workspace_path_key(root);
    key.starts_with(&root_key).then(|| root.to_path_buf())
}

impl Entry {
    fn open(tab: &TabState, folder_root: Option<&Path>) -> Self {
        Self {
            title: tab.title.clone(),
            path: tab.path.clone(),
            tab: Some(tab.id),
            folder: folder_containing(tab.path.as_deref(), folder_root),
        }
    }

    fn disk(path: PathBuf, folder: Option<PathBuf>) -> Self {
        Self {
            title: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: Some(path),
            tab: None,
            folder,
        }
    }

    fn matches(&self, tab: &TabState) -> bool {
        self.tab == Some(tab.id)
            || self
                .path
                .as_deref()
                .zip(tab.path.as_deref())
                .is_some_and(|(a, b)| same_workspace_path(a, b))
    }

    fn snapshot(&self, wb: &Workbench, cx: &mut App) -> Result<Document, String> {
        if let Some(tab) = wb.tabs.iter().find(|tab| self.matches(tab)) {
            return Ok(tab.writer.update(cx, |writer, _| Document {
                title: tab.title.clone(),
                path: tab.path.clone(),
                source: Some(writer.snapshot_markdown()),
                base: writer.base_dir.clone(),
                folder: self.folder.clone(),
                draft_dir: writer.draft_images_dir.clone(),
                draft_assets: writer.draft_assets.iter().cloned().collect(),
            }));
        }
        if self.tab.is_some() {
            return Err(if wb.prefs.language.is_english() {
                format!("{} was closed. Select it again.", self.title)
            } else {
                format!("{} 已关闭，请重新选择。", self.title)
            });
        }
        Ok(Document {
            title: self.title.clone(),
            path: self.path.clone(),
            folder: self.folder.clone(),
            ..Default::default()
        })
    }
}

struct Checked {
    version: (usize, bool, u64),
    report: CheckReport,
    online: bool,
}

#[derive(Default)]
pub(super) struct PublishTools {
    mode: Mode,
    active: bool,
    entries: Vec<Entry>,
    checked: Option<Checked>,
    page: usize,
    download: bool,
    bundle: Option<(PathBuf, BundleReport)>,
    pending: Option<Arc<MergedDocument>>,
    merged: Option<Arc<MergedDocument>>,
    error: Option<String>,
    note: Option<String>,
    job: Option<Arc<()>>,
}

impl PublishTools {
    pub(super) fn input_focused(&self, _window: &Window, _cx: &App) -> bool {
        false
    }

    pub(super) fn release_if_closed(&mut self, overlay: &OverlayKind, cx: &App) {
        if self.active && *overlay != OverlayKind::Publish {
            // Drop the sole strong job token here. This handles Escape and
            // shortcuts in exactly the same way as clicking the close button.
            self.job = None;
            let merged = self.merged.take();
            let previous = std::mem::replace(
                self,
                Self {
                    merged,
                    ..Default::default()
                },
            );
            cx.background_executor()
                .spawn(async move { drop(previous) })
                .detach();
        }
        if *overlay != OverlayKind::Export {
            self.clear_merged(cx);
        }
    }

    fn clear_merged(&mut self, cx: &App) {
        if let Some(merged) = self.merged.take() {
            cx.background_executor()
                .spawn(async move { drop(merged) })
                .detach();
        }
    }

    fn start(&mut self) -> Weak<()> {
        self.note = None;
        self.error = None;
        let id = Arc::new(());
        let ticket = Arc::downgrade(&id);
        self.job = Some(id);
        ticket
    }

    fn owns(&self, ticket: &Weak<()>) -> bool {
        self.job
            .as_ref()
            .is_some_and(|id| Weak::ptr_eq(ticket, &Arc::downgrade(id)))
    }

    fn add(&mut self, items: Vec<Entry>, english: bool) {
        let mut added = 0;
        let mut full = false;
        for item in items {
            if let Some(found) = self.entries.iter_mut().find(|e| {
                (item.tab.is_some() && item.tab == e.tab)
                    || item
                        .path
                        .as_deref()
                        .zip(e.path.as_deref())
                        .is_some_and(|(a, b)| same_workspace_path(a, b))
            }) {
                if item.folder.is_some() {
                    found.folder = item.folder;
                }
                continue;
            }
            if self.entries.len() >= MAX_CHAPTERS {
                full = true;
                break;
            }
            self.entries.push(item);
            added += 1;
        }
        self.error = None;
        self.note = if full {
            Some(
                if english {
                    "Only the first 256 files were added. Review the list before exporting."
                } else {
                    "最多添加 256 篇，请核对清单后再导出。"
                }
                .into(),
            )
        } else if added == 0 {
            Some(
                if english {
                    "No new Markdown documents found."
                } else {
                    "未找到新的 Markdown 文稿。"
                }
                .into(),
            )
        } else {
            None
        };
    }
}

pub(super) enum ExportDocument {
    Tab {
        path: Option<PathBuf>,
        base: Option<PathBuf>,
        source: String,
    },
    Merged(Arc<MergedDocument>),
}

impl ExportDocument {
    pub(super) fn markdown(&self) -> &str {
        match self {
            Self::Tab { source, .. } => source,
            Self::Merged(doc) => &doc.source,
        }
    }
    pub(super) fn base_dir(&self) -> Option<&Path> {
        match self {
            Self::Tab { base, .. } => base.as_deref(),
            Self::Merged(doc) => Some(doc.directory.path()),
        }
    }
    pub(super) fn path(&self) -> Option<&Path> {
        match self {
            Self::Tab { path, .. } => path.as_deref(),
            Self::Merged(doc) => doc.inputs.first().map(PathBuf::as_path),
        }
    }
    pub(super) fn inputs(&self) -> impl Iterator<Item = &Path> {
        let inputs: &[PathBuf] = match self {
            Self::Tab { .. } => &[],
            Self::Merged(doc) => &doc.inputs,
        };
        inputs.iter().map(PathBuf::as_path)
    }
    pub(super) fn is_merged(&self) -> bool {
        matches!(self, Self::Merged(_))
    }
    pub(super) fn stem(&self) -> &str {
        if self.is_merged() {
            "merged"
        } else {
            self.path()
                .and_then(Path::file_stem)
                .and_then(|s| s.to_str())
                .unwrap_or("marktype-export")
        }
    }
}

impl Workbench {
    pub(super) fn export_document(&self, cx: &mut App) -> Option<ExportDocument> {
        if let Some(id) = self.export.source_id {
            let tab = self.tabs.iter().find(|tab| tab.id == id)?;
            Some(ExportDocument::Tab {
                path: tab.path.clone(),
                source: tab.writer.update(cx, |v, _| v.snapshot_markdown()),
                base: tab.writer.read(cx).base_dir.clone(),
            })
        } else {
            self.publish.merged.clone().map(ExportDocument::Merged)
        }
    }

    pub(super) fn prepare_export(
        &mut self,
        fmt: ExportFormat,
        merged: Option<Arc<MergedDocument>>,
        cx: &mut Context<Self>,
    ) {
        self.close_pdf_preview(cx);
        self.close_gallery(cx);
        if self.export.running {
            self.overlay = OverlayKind::Export;
            cx.notify();
            return;
        }
        self.publish.clear_merged(cx);
        self.publish.merged = merged;
        self.sync_export_templates();
        self.export.format = fmt;
        self.export.source_id = None;
        self.export.prepare_form();
        self.refresh_typst_status(cx);
        let english = self.prefs.language.is_english();
        let fm = if let Some(doc) = &self.publish.merged {
            let n = doc.chapters;
            self.export.source_label = if english {
                format!("Merged manuscript · {n} documents")
            } else {
                format!("合并文稿 · {n} 篇文稿")
            };
            // Keep the first chapter heading in the body. The book gets its
            // own editable metadata and the selected template's defaults.
            let title = if english {
                "Merged manuscript"
            } else {
                "合并文稿"
            };
            self.export.metadata = default_metadata_for_doc("", title);
            Some(parse_frontmatter(""))
        } else if let Some(tab) = self.tabs.get(self.active_tab) {
            self.export.source_id = Some(tab.id);
            self.export.source_label = tab.document_identity(cx);
            let md = tab.writer.update(cx, |v, _| v.snapshot_markdown());
            self.export.metadata = default_metadata_for_doc(&md, &tab.title);
            Some(parse_frontmatter(&md))
        } else {
            None
        };
        if let Some(fm) = fm {
            self.export.choices = TemplateChoices::for_doc(
                &fm,
                self.prefs.default_show_cover,
                self.prefs.default_show_toc,
            );
            self.export.apply_template_defaults();
        }
        self.export_inputs_dirty = true;
        self.overlay = OverlayKind::Export;
        cx.notify();
    }

    fn begin_publish(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.export.running {
            self.overlay = OverlayKind::Export;
            cx.notify();
            return false;
        }
        self.publish.release_if_closed(&OverlayKind::None, cx);
        self.publish.active = true;
        self.publish.mode = mode;
        if mode != Mode::Merge {
            let Some(tab) = self.tabs.get(self.active_tab) else {
                return false;
            };
            self.publish
                .entries
                .push(Entry::open(tab, self.folder_root.as_deref()));
        }
        self.overlay = OverlayKind::Publish;
        window.focus(&self.wb_focus, cx);
        cx.notify();
        true
    }

    pub(super) fn open_merge_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_publish(Mode::Merge, window, cx);
        if self.publish.entries.is_empty()
            && let Some(root) = self.folder_root.clone()
        {
            let manifest_path = root.join(BOOK_MANIFEST_FILE);
            if manifest_path.is_file() {
                match self.load_book_manifest_from(&manifest_path, cx) {
                    Ok((loaded, skipped)) if loaded > 0 => {
                        let en = self.prefs.language.is_english();
                        self.publish.note = Some(if skipped > 0 {
                            if en {
                                format!(
                                    "Loaded {} from {BOOK_MANIFEST_FILE} ({skipped} skipped).",
                                    en_count(loaded, "chapter", "chapters")
                                )
                            } else {
                                format!(
                                    "已从 {BOOK_MANIFEST_FILE} 载入 {loaded} 章（跳过 {skipped} 项）。"
                                )
                            }
                        } else if en {
                            format!(
                                "Loaded {} from {BOOK_MANIFEST_FILE}.",
                                en_count(loaded, "chapter", "chapters")
                            )
                        } else {
                            format!("已从 {BOOK_MANIFEST_FILE} 载入 {loaded} 章。")
                        });
                        cx.notify();
                    }
                    Ok(_) => {}
                    Err(err) => {
                        self.publish.error = Some(err);
                        cx.notify();
                    }
                }
            }
        }
    }
    pub(super) fn open_preflight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.begin_publish(Mode::Preflight, window, cx) {
            self.run_checks(false, window, cx);
        }
    }
    pub(super) fn open_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_publish(Mode::Bundle, window, cx);
    }
    fn dismiss_publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == OverlayKind::Publish {
            self.overlay = OverlayKind::None;
            self.publish.release_if_closed(&self.overlay, cx);
            self.focus_tab(self.active_tab, window, cx);
            cx.notify();
        }
    }

    fn add_tabs(&mut self, cx: &mut Context<Self>) {
        let folder_root = self.folder_root.as_deref();
        let entries = self
            .tabs
            .iter()
            .filter(|tab| {
                (!tab.is_initial_welcome || tab.is_dirty(cx))
                    && tab.path.as_deref().is_none_or(tools::is_markdown)
            })
            .map(|tab| Entry::open(tab, folder_root))
            .collect();
        self.publish.add(entries, self.prefs.language.is_english());
        cx.notify();
    }

    fn pick_chapters(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.publish.job.is_some() {
            return;
        }
        let english = self.prefs.language.is_english();
        let prompt = match (folder, english) {
            (true, true) => "Add a Markdown folder",
            (true, false) => "添加 Markdown 文件夹",
            (false, true) => "Add Markdown files",
            (false, false) => "添加 Markdown 文件",
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !folder,
            prompt: Some(prompt.into()),
        });
        let ticket = self.publish.start();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let pick = rx.await;
            let cancelled = ticket.clone();
            let result = match pick {
                Ok(Ok(Some(paths))) => Some(
                    cx.background_executor()
                        .spawn(async move {
                            let mut entries = Vec::new();
                            let mut unreadable = 0;
                            for path in paths {
                                if cancelled.strong_count() == 0 {
                                    break;
                                }
                                if folder {
                                    let scan = crate::storage::scan_workspace(&path, || {
                                        cancelled.strong_count() == 0
                                    });
                                    unreadable += scan.unreadable;
                                    entries.extend(
                                        scan.entries
                                            .into_iter()
                                            .filter(|e| !e.is_dir && tools::is_markdown(&e.path))
                                            .map(|e| Entry::disk(e.path, Some(path.clone()))),
                                    );
                                } else if tools::is_markdown(&path) && path.is_file() {
                                    entries.push(Entry::disk(path, None));
                                } else {
                                    unreadable += 1;
                                }
                            }
                            (entries, unreadable)
                        })
                        .await,
                ),
                _ => None,
            };
            let _ = cx.update(|_, cx| {
                let _ = this.update(cx, |wb, cx| {
                    if !wb.current_publish(&ticket) {
                        return;
                    }
                    wb.publish.job = None;
                    if let Some((items, unreadable)) = result {
                        wb.publish.add(items, english);
                        if unreadable > 0 {
                            wb.publish.error = Some(if english {
                                format!("Skipped {unreadable} unreadable or unsupported items.")
                            } else {
                                format!("已跳过 {unreadable} 个无法读取或不支持的项目。")
                            });
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn current_publish(&self, ticket: &Weak<()>) -> bool {
        *self.overlay.underlying() == OverlayKind::Publish && self.publish.owns(ticket)
    }

    /// The only task owner is the dialog. Stale callbacks cannot publish
    /// warnings, navigate another tab or replace a subsequent job's state.
    fn publish_job<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&dyn Fn() -> bool) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let ticket = self.publish.start();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let worker = ticket.clone();
            let result = cx
                .background_executor()
                .spawn(async move { work(&|| worker.strong_count() == 0) })
                .await;
            let _ = cx.update(|_, cx| {
                let _ = this.update(cx, |wb, cx| {
                    if !wb.current_publish(&ticket) {
                        return;
                    }
                    wb.publish.job = None;
                    match result {
                        Ok(value) => done(wb, value, cx),
                        Err(error) => wb.publish.error = Some(error),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn start_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.publish.job.is_some() {
            return;
        }
        let english = self.prefs.language.is_english();
        let download = self.publish.download;
        let mut docs = Vec::new();
        let mut bytes = 0usize;
        for entry in &self.publish.entries {
            match entry.snapshot(self, cx) {
                Ok(doc) => {
                    bytes += doc.source.as_ref().map_or(0, String::len);
                    if bytes as u64 > crate::storage::MAX_DOC_BYTES {
                        self.publish.error = Some(
                            if english {
                                "The manuscript exceeds 32 MiB. Export fewer chapters."
                            } else {
                                "文稿超过 32 MiB，请分批合并。"
                            }
                            .into(),
                        );
                        cx.notify();
                        return;
                    }
                    docs.push(doc);
                }
                Err(err) => {
                    self.publish.error = Some(err);
                    cx.notify();
                    return;
                }
            }
        }
        self.publish_job(
            window,
            cx,
            move |cancelled| tools::merge(docs, download, english, cancelled),
            |wb, merged, cx| {
                // PendingImages may temporarily cover this tool during an
                // exit prompt. Keep the result without replacing that prompt.
                if wb.overlay == OverlayKind::Publish && merged.warnings.is_empty() {
                    wb.prepare_export(ExportFormat::TypstPdf, Some(Arc::new(merged)), cx);
                } else {
                    wb.publish.pending = Some(Arc::new(merged));
                }
            },
        );
    }

    fn run_checks(&mut self, online: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.publish.job.is_some() {
            return;
        }
        let Some(entry) = self.publish.entries.first() else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| entry.matches(tab)) else {
            return;
        };
        let english = self.prefs.language.is_english();
        let doc = match entry.snapshot(self, cx) {
            Ok(doc) => doc,
            Err(err) => {
                self.publish.error = Some(err);
                cx.notify();
                return;
            }
        };
        let version = tab.search_version(cx);
        self.publish.checked = None;
        self.publish.page = 0;
        self.publish_job(
            window,
            cx,
            move |cancelled| tools::preflight(doc, online, english, cancelled),
            move |wb, report, _| {
                wb.publish.checked = Some(Checked {
                    version,
                    report,
                    online,
                });
            },
        );
    }

    pub(super) fn apply_preflight_fix(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.publish.job.is_some() {
            return;
        }
        let Some(checked) = &self.publish.checked else {
            return;
        };
        let online = checked.online;
        let Some(issue) = checked.report.issues.get(index) else {
            return;
        };
        let Some(fix) = issue.fix.clone() else {
            return;
        };
        let start = issue.start;
        let Some(entry) = self.publish.entries.first().cloned() else {
            return;
        };
        match fix {
            tools::QuickFix::FixHeadingLevel {
                target_level: expected,
            } => {
                let Some(tab) = self.tabs.iter().find(|t| entry.matches(t)) else {
                    return;
                };
                let writer = tab.writer.clone();
                let source = writer.update(cx, |w, _| w.snapshot_markdown());
                if start > source.len() || !source.is_char_boundary(start) {
                    return;
                }
                let line_start = source[..start].rfind('\n').map_or(0, |p| p + 1);
                let line_end = source[start..]
                    .find('\n')
                    .map_or(source.len(), |p| start + p);
                let line = &source[line_start..line_end];
                let indent = line
                    .bytes()
                    .take_while(|&b| b == b' ' || b == b'\t')
                    .count();
                let hashes = line[indent..].bytes().take_while(|&b| b == b'#').count();
                if hashes == 0 {
                    return;
                }
                let replacement = "#".repeat(expected.clamp(1, 6) as usize);
                let mut updated = String::with_capacity(source.len());
                updated.push_str(&source[..line_start + indent]);
                updated.push_str(&replacement);
                updated.push_str(&source[line_start + indent + hashes..]);
                writer.update(cx, |w, cx| {
                    w.replace_source_all_with_baseline(&source, &updated, window, cx)
                });
            }
            tools::QuickFix::RemoveEmptyHeading => {
                let Some(tab) = self.tabs.iter().find(|t| entry.matches(t)) else {
                    return;
                };
                let writer = tab.writer.clone();
                let source = writer.update(cx, |w, _| w.snapshot_markdown());
                if start > source.len() || !source.is_char_boundary(start) {
                    return;
                }
                let line_start = source[..start].rfind('\n').map_or(0, |p| p + 1);
                let line_end = source[start..]
                    .find('\n')
                    .map_or(source.len(), |p| start + p);
                let (del_start, del_end) = if line_end < source.len() {
                    (line_start, line_end + 1)
                } else if line_start > 0 {
                    let prev = if source[..line_start].ends_with("\r\n") {
                        line_start - 2
                    } else {
                        line_start - 1
                    };
                    (prev, line_end)
                } else {
                    (line_start, line_end)
                };
                let mut updated = String::with_capacity(source.len());
                updated.push_str(&source[..del_start]);
                updated.push_str(&source[del_end..]);
                writer.update(cx, |w, cx| {
                    w.replace_source_all_with_baseline(&source, &updated, window, cx)
                });
            }
            tools::QuickFix::CreateMissingNote { rel_path: rel } => {
                if let Err(err) = self.create_missing_note_on_disk(
                    &rel,
                    entry.path.as_deref().and_then(Path::parent),
                    cx,
                ) {
                    self.show_toast(FeedbackTone::Error, err, cx);
                    return;
                }
            }
        }
        self.run_checks(online, window, cx);
    }

    fn jump_to_issue(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(checked) = &self.publish.checked else {
            return;
        };
        let Some(issue) = checked.report.issues.get(index) else {
            return;
        };
        let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.search_version(cx) == checked.version)
        else {
            self.publish.error = Some(
                if self.prefs.language.is_english() {
                    "The document has changed. Run the check again."
                } else {
                    "文稿已经变化，请重新检查。"
                }
                .into(),
            );
            cx.notify();
            return;
        };
        let range = issue.target.clone().unwrap_or(issue.start..issue.start);
        self.overlay = OverlayKind::None;
        if i == self.active_tab {
            self.remember_location(cx);
        }
        self.switch_to_tab(i, window, cx);
        self.tabs[i].writer.update(cx, |writer, cx| {
            writer.scroll_anim = None;
            writer.jump_to_top = false;
            writer.mode(true, writer.read_only, window, cx);
            if writer.editor.document.source().get(range.clone()).is_some() {
                writer.select_source_highlight(Some(range), cx);
            }
        });
        cx.notify();
    }

    pub(super) fn save_book_manifest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let en = self.prefs.language.is_english();
        if self.publish.entries.is_empty() {
            return;
        }
        if let Some(root) = self.folder_root.clone() {
            let dest = root.join(BOOK_MANIFEST_FILE);
            let entries = self.publish.entries.clone();
            let download = self.publish.download;
            match serialize_book_manifest(&root, &entries, download, String::new()) {
                Ok((json, skipped)) => {
                    if let Err(err) = crate::storage::write_atomic_bytes(&dest, json.as_bytes()) {
                        self.publish.error = Some(err.to_string());
                    } else {
                        self.publish.error = None;
                        self.publish.note = Some(if skipped > 0 {
                            if en {
                                format!(
                                    "Saved {BOOK_MANIFEST_FILE} ({skipped} unsaved or external tabs skipped)."
                                )
                            } else {
                                format!(
                                    "已保存 {BOOK_MANIFEST_FILE}（跳过 {skipped} 篇未保存或工作区外文稿）。"
                                )
                            }
                        } else if en {
                            format!("Saved {BOOK_MANIFEST_FILE}.")
                        } else {
                            format!("已保存 {BOOK_MANIFEST_FILE}。")
                        });
                    }
                }
                Err(err) => self.publish.error = Some(err),
            }
            cx.notify();
            return;
        }
        let start = self
            .publish
            .entries
            .iter()
            .find_map(|e| e.path.as_deref().and_then(Path::parent))
            .map(Path::to_path_buf)
            .unwrap_or_else(default_user_dir);
        let rx = cx.prompt_for_new_path(&start, Some(BOOK_MANIFEST_FILE));
        let entries = self.publish.entries.clone();
        let download = self.publish.download;
        let ticket = self.publish.start();
        cx.spawn_in(window, async move |this, cx| {
            let pick = rx.await;
            let _ = cx.update(|_, cx| {
                let _ = this.update(cx, |wb, cx| {
                    if !wb.current_publish(&ticket) {
                        return;
                    }
                    wb.publish.job = None;
                    let Ok(Ok(Some(dest))) = pick else {
                        cx.notify();
                        return;
                    };
                    let base = dest.parent().map(Path::to_path_buf).unwrap_or(start);
                    match serialize_book_manifest(&base, &entries, download, String::new()) {
                        Ok((json, skipped)) => {
                            if let Err(err) =
                                crate::storage::write_atomic_bytes(&dest, json.as_bytes())
                            {
                                wb.publish.error = Some(err.to_string());
                            } else {
                                wb.publish.error = None;
                                wb.publish.note = Some(if skipped > 0 {
                                    if en {
                                        format!("Saved book manifest ({skipped} skipped).")
                                    } else {
                                        format!("已保存书单（跳过 {skipped} 项）。")
                                    }
                                } else if en {
                                    "Saved book manifest.".into()
                                } else {
                                    "已保存书单。".into()
                                });
                            }
                        }
                        Err(err) => wb.publish.error = Some(err),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(super) fn load_book_manifest_from(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Result<(usize, usize), String> {
        let en = self.prefs.language.is_english();
        let raw = std::fs::read(path).map_err(|e| e.to_string())?;
        let base_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let (manifest, paths, skipped) = parse_book_manifest(&raw, base_dir, en)?;
        let folder_root = self
            .folder_root
            .clone()
            .or_else(|| Some(base_dir.to_path_buf()));
        let mut rebuilt = Vec::new();
        for p in paths {
            if let Some(tab) = self.tabs.iter().find(|t| {
                t.path
                    .as_deref()
                    .is_some_and(|tp| same_workspace_path(tp, &p))
            }) {
                rebuilt.push(Entry::open(tab, folder_root.as_deref()));
            } else {
                rebuilt.push(Entry::disk(p, folder_root.clone()));
            }
        }
        let loaded = rebuilt.len();
        self.publish.entries = rebuilt;
        self.publish.download = manifest.download_remote_images;
        self.publish.page = 0;
        self.publish.error = None;
        cx.notify();
        Ok((loaded, skipped))
    }

    pub(super) fn pick_book_manifest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.publish.job.is_some() {
            return;
        }
        let en = self.prefs.language.is_english();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if en {
                    "Load book manifest (.marktype-book.json)"
                } else {
                    "载入合集书单 (.marktype-book.json)"
                }
                .into(),
            ),
        });
        let ticket = self.publish.start();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let pick = rx.await;
            let _ = cx.update(|_, cx| {
                let _ = this.update(cx, |wb, cx| {
                    if !wb.current_publish(&ticket) {
                        return;
                    }
                    wb.publish.job = None;
                    let Ok(Ok(Some(paths))) = pick else {
                        cx.notify();
                        return;
                    };
                    let Some(path) = paths.into_iter().next() else {
                        cx.notify();
                        return;
                    };
                    match wb.load_book_manifest_from(&path, cx) {
                        Ok((loaded, skipped)) => {
                            wb.publish.note = Some(if skipped > 0 {
                                if en {
                                    format!(
                                        "Loaded {} ({skipped} skipped).",
                                        en_count(loaded, "chapter", "chapters")
                                    )
                                } else {
                                    format!("已载入 {loaded} 章（跳过 {skipped} 项）。")
                                }
                            } else if en {
                                format!("Loaded {}.", en_count(loaded, "chapter", "chapters"))
                            } else {
                                format!("已载入 {loaded} 章。")
                            });
                        }
                        Err(err) => wb.publish.error = Some(err),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn save_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.publish.job.is_some() {
            return;
        }
        let Some(entry) = self.publish.entries.first().cloned() else {
            return;
        };
        let start = entry
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .unwrap_or_else(default_user_dir);
        let stem = entry
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .and_then(|s| s.to_str())
            .unwrap_or("marktype");
        let rx = cx.prompt_for_new_path(&start, Some(&format!("{stem}.zip")));
        let ticket = self.publish.start();
        self.publish.bundle = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let pick = rx.await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |wb, cx| {
                    if !wb.current_publish(&ticket) {
                        return;
                    }
                    wb.publish.job = None;
                    cx.notify();
                    let Ok(Ok(Some(dest))) = pick else {
                        return;
                    };
                    let english = wb.prefs.language.is_english();
                    if export_overwrites_document(
                        &dest,
                        entry.path.as_deref(),
                        wb.tabs.iter().filter_map(|t| t.path.as_deref()),
                    ) || export_targets_template_dir(
                        &dest,
                        &user_templates_dir(&wb.app_data_dir),
                    ) {
                        wb.publish.error = Some(
                            if english {
                                "Choose a destination outside your open documents and templates."
                            } else {
                                "请选择未打开且不在模板目录内的文件。"
                            }
                            .into(),
                        );
                        return;
                    }
                    let doc = match entry.snapshot(wb, cx) {
                        Ok(doc) => doc,
                        Err(err) => {
                            wb.publish.error = Some(err);
                            return;
                        }
                    };
                    let download = wb.publish.download;
                    wb.publish_job(
                        window,
                        cx,
                        move |cancelled| {
                            let report = tools::bundle(doc, &dest, download, english, cancelled)?;
                            Ok((dest, report))
                        },
                        |wb, report, _| wb.publish.bundle = Some(report),
                    );
                });
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_workers_cannot_replace_new_results() {
        let mut tools = PublishTools::default();
        let first = tools.start();
        let second = tools.start();
        assert_eq!(first.strong_count(), 0);
        assert!(!tools.owns(&first));
        assert!(tools.owns(&second));
        tools.job = None;
        assert_eq!(second.strong_count(), 0);
        assert!(!tools.owns(&second));
    }

    #[test]
    fn selected_documents_stay_ordered_and_deduplicate_across_folder_file_and_tab() {
        let mut tools = PublishTools::default();
        tools.add(
            vec![
                Entry::disk("b.md".into(), None),
                Entry::disk("a.md".into(), None),
            ],
            true,
        );
        tools.add(
            vec![
                Entry::disk("a.md".into(), Some(".".into())),
                Entry::disk("c.md".into(), None),
            ],
            true,
        );
        assert_eq!(
            tools
                .entries
                .iter()
                .map(|e| e.title.as_str())
                .collect::<Vec<_>>(),
            vec!["b.md", "a.md", "c.md"]
        );
        assert_eq!(tools.entries[1].folder.as_deref(), Some(Path::new(".")));
    }

    #[test]
    fn book_manifest_round_trips_and_rejects_traversal_and_oversized_input() {
        let dir = tempfile::tempdir().unwrap();
        let chapters_dir = dir.path().join("chapters");
        std::fs::create_dir_all(&chapters_dir).unwrap();
        let ch1 = dir.path().join("intro.md");
        let ch2 = chapters_dir.join("part2.md");
        std::fs::write(&ch1, "# Intro").unwrap();
        std::fs::write(&ch2, "# Part 2").unwrap();
        let entries = vec![
            Entry::disk(ch1.clone(), Some(dir.path().to_path_buf())),
            Entry {
                title: "Untitled".into(),
                path: None,
                tab: Some(9),
                folder: None,
            },
            Entry::disk(ch2.clone(), Some(dir.path().to_path_buf())),
        ];
        let (json, skipped) =
            serialize_book_manifest(dir.path(), &entries, true, "My Book".into()).unwrap();
        assert_eq!(skipped, 1);
        assert!(json.contains("\"chapters/part2.md\""), "{json}");

        let (manifest, parsed_paths, parse_skipped) =
            parse_book_manifest(json.as_bytes(), dir.path(), true).unwrap();
        assert!(manifest.download_remote_images);
        assert_eq!(parse_skipped, 0);
        assert_eq!(parsed_paths.len(), 2);

        let traversal = br#"{"version":1,"chapters":["intro.md","../outside.md","missing.md"]}"#;
        let (_, safe_paths, bad_skipped) =
            parse_book_manifest(traversal, dir.path(), true).unwrap();
        assert_eq!(safe_paths.len(), 1);
        assert_eq!(bad_skipped, 2);

        let big = vec![b' '; MAX_BOOK_MANIFEST_BYTES + 1];
        assert!(parse_book_manifest(&big, dir.path(), true).is_err());
        assert!(parse_book_manifest(br#"{"version":9}"#, dir.path(), true).is_err());
    }
}
