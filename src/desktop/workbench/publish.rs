//! Publish tools operate on snapshots. The original tabs stay editable and no
//! temporary manuscript ever enters the workspace, recovery log or recent list.
mod dialog;

use super::*;
use crate::export::publish::{
    self as tools, BundleReport, CheckReport, Document, MAX_CHAPTERS, MergedDocument,
};
use std::sync::{Arc, Weak};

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

impl Entry {
    fn open(tab: &TabState) -> Self {
        Self {
            title: tab.title.clone(),
            path: tab.path.clone(),
            tab: Some(tab.id),
            folder: None,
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
        self.export.typst_status = crate::export::typst::runner::detect_typst();
        let english = self.prefs.language.is_english();
        let fm = if let Some(doc) = &self.publish.merged {
            let n = doc.chapters;
            self.export.source_label = if english {
                format!("Merged PDF · {n} documents")
            } else {
                format!("合并 PDF · {n} 篇文稿")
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
            self.publish.entries.push(Entry::open(tab));
        }
        self.overlay = OverlayKind::Publish;
        window.focus(&self.wb_focus, cx);
        cx.notify();
        true
    }

    pub(super) fn open_merge_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_publish(Mode::Merge, window, cx);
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
        let entries = self
            .tabs
            .iter()
            .filter(|tab| {
                (!tab.is_initial_welcome || tab.is_dirty(cx))
                    && tab.path.as_deref().is_none_or(tools::is_markdown)
            })
            .map(Entry::open)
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
}
