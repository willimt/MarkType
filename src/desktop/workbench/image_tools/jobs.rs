//! Work is sequential and deduplicated by source. Each successful result is
//! associated with its original row numbers, including repeated references.

use super::super::image_drop::{ImageFile, load_image};
use super::*;
use crate::desktop::s3;
use crate::export::publish::Web;
use crate::preferences::S3Settings;
use std::collections::HashMap;

struct Group {
    url: String,
    rows: Vec<usize>,
    file: Option<ImageFile>,
}

enum Housekeeping {
    Scan(cleanup::Inventory),
    Archive(cleanup::Archive),
    Restore(cleanup::Archive),
}

fn group_rows(pictures: &[Picture], selection: &BTreeSet<usize>, task: Action) -> Vec<Group> {
    let mut index = HashMap::new();
    let mut groups = Vec::new();
    for &row in selection {
        let Some(pic) = pictures.get(row).filter(|pic| task.applies(pic)) else {
            continue;
        };
        let at = index.entry(&pic.url).or_insert_with(|| {
            let at = groups.len();
            groups.push(Group {
                url: pic.url.clone(),
                rows: Vec::new(),
                file: None,
            });
            at
        });
        groups[*at].rows.push(row);
    }
    groups
}

fn trimmed_url(value: &str) -> Option<String> {
    if !value.starts_with("https://") || value.contains(['\\', '\r', '\n', '\0', '?', '#']) {
        return None;
    }
    let url = url::Url::parse(value).ok()?;
    if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(url.as_str().trim_end_matches('/').to_owned())
}

fn rewrite(source: &str, from: &str, to: &str) -> Option<String> {
    // Matching a path segment prevents replacing e.g. "img.example" in
    // "img.example.net". Never copy a signed query string to a different host.
    let canonical = trimmed_url(source)?;
    let suffix = canonical.strip_prefix(from)?.strip_prefix('/')?;
    if suffix.is_empty() || from == to {
        return None;
    }
    Some(format!("{to}/{suffix}"))
}

impl Panel {
    pub(super) fn prefixes(&self, en: bool, cx: &App) -> Result<(String, String), String> {
        let error = tr_image(
            en,
            "请输入两个不同的 HTTPS 地址前缀，不含参数或凭据。",
            "Enter two different HTTPS prefixes without credentials or parameters.",
        );
        let from = trimmed_url(&self.value(Field::From, cx)).ok_or(error)?;
        let to = trimmed_url(&self.value(Field::To, cx)).ok_or(error)?;
        if from == to || to.len() > 2048 {
            return Err(error.into());
        }
        Ok((from, to))
    }
}

struct Upload {
    settings: S3Settings,
    keys: (String, String),
    options: UploadOptions,
}

struct Job {
    task: Action,
    edit: raster::Edit,
    prefixes: Option<(String, String)>,
    upload: Option<Upload>,
    base: PathBuf,
    folder: String,
    draft: bool,
    cache: RemoteImageCache,
    web: Option<Web>,
    stop: Arc<AtomicBool>,
    en: bool,
}

#[derive(Default)]
struct Outcome {
    url: Option<String>,
    draft: Option<String>,
    detail: String,
    preview: Option<Arc<Image>>,
}

#[derive(Default)]
pub(super) struct Batch {
    pub changes: Vec<(usize, String)>,
    pub prepared: Option<(String, Vec<Picture>)>,
    drafts: Vec<String>,
    results: Vec<(usize, Result<String, String>)>,
    preview: Option<(Arc<Image>, String)>,
}

impl Batch {
    fn prepare(&mut self, source: &str, pictures: &[Picture]) {
        self.changes.sort_unstable_by_key(|(index, _)| *index);
        self.prepared = refs::replace(source, pictures, &self.changes);
    }

    fn report(&mut self, rows: Vec<usize>, result: Result<Outcome, String>) {
        let detail = match result {
            Ok(output) => {
                if let Some(url) = output.url {
                    self.changes
                        .extend(rows.iter().map(|&row| (row, url.clone())));
                }
                if let Some(draft) = output.draft {
                    self.drafts.push(draft);
                }
                if let Some(preview) = output.preview {
                    self.preview = Some((preview, output.detail.clone()));
                }
                Ok(output.detail)
            }
            Err(err) => Err(err),
        };
        self.results
            .extend(rows.into_iter().map(|row| (row, detail.clone())));
    }
}

fn payload_detail(payload: &ImagePayload, en: bool) -> Result<String, String> {
    let dimensions = if payload.format == MediaFormat::Svg {
        "SVG".to_owned()
    } else {
        let size = image::ImageReader::new(std::io::Cursor::new(&payload.bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok())
            .filter(|&(w, h)| w > 0 && h > 0)
            .ok_or_else(|| tr_image(en, "图片头损坏。", "Invalid image header."))?;
        format!("{} × {} px", size.0, size.1)
    };
    Ok(format!(
        "{dimensions} · {}",
        format_bytes(payload.bytes.len() as u64)
    ))
}

impl Job {
    fn check_cancelled(&self) -> Result<(), String> {
        if self.stop.load(Ordering::Acquire) {
            return Err(tr_image(self.en, "已停止。", "Stopped.").into());
        }
        Ok(())
    }

    fn save(&self, image: &ImagePayload, detail: String) -> Result<Outcome, String> {
        self.check_cancelled()?;
        let folder = self.folder.trim();
        let folder = if folder.is_empty() { "assets" } else { folder };
        if folder.contains(':')
            || !Path::new(folder)
                .components()
                .all(|entry| matches!(entry, std::path::Component::Normal(_)))
        {
            return Err(tr_image(
                self.en,
                "请在设置中填写相对图片目录。",
                "Configure a relative assets folder.",
            )
            .into());
        }
        if self.draft {
            std::fs::create_dir_all(&self.base).map_err(|e| e.to_string())?;
        }
        cleanup::safe_folder(&self.base, Path::new(folder)).map_err(|_| {
            tr_image(
                self.en,
                "图片目录不可用或包含链接。",
                "Assets folder is unavailable or linked.",
            )
        })?;
        let (_, rel) = save_image_in(&self.base, folder, &image.bytes, image.format.ext())
            .map_err(|e| e.to_string())?;
        Ok(Outcome {
            url: Some(crate::export::encode_url_path(&rel)),
            draft: self.draft.then_some(rel),
            detail,
            ..Default::default()
        })
    }

    fn process(&mut self, group: &Group) -> Result<Outcome, String> {
        self.check_cancelled()?;
        let en = self.en;
        if let Some((from, to)) = &self.prefixes {
            let url = rewrite(&group.url, from, to).ok_or_else(|| {
                tr_image(
                    en,
                    "前缀不匹配，或地址含参数。",
                    "Prefix mismatch or URL contains parameters.",
                )
            })?;
            return Ok(Outcome {
                url: Some(url),
                detail: tr_image(en, "已更换地址", "Address replaced").into(),
                ..Default::default()
            });
        }
        let remote = crate::desktop::media::is_allowed_remote_url(&group.url);
        let payload = if remote
            && matches!(
                self.task,
                Action::Check | Action::Download | Action::Migrate
            ) {
            // Explicit batch requests share the publish tool's public-address
            // policy, redirect checks, timeout and budget across the whole job.
            let web = self.web.get_or_insert_with(|| Web::new(en));
            let bytes = web.fetch(&group.url, true, &|| self.stop.load(Ordering::Acquire))?;
            let format = MediaFormat::sniff(&bytes, None).ok_or_else(|| {
                tr_image(
                    en,
                    "服务器未返回支持的图片。",
                    "Server did not return a supported image.",
                )
            })?;
            ImagePayload {
                bytes,
                format,
                alt: String::new(),
                original_name: None,
            }
        } else {
            let file = group.file.as_ref().ok_or_else(|| {
                if remote {
                    tr_image(en, "请先下载此图片。", "Download the image first.")
                } else {
                    tr_image(
                        en,
                        "文件缺失，或超出文稿目录。",
                        "File missing or outside the document folder.",
                    )
                }
            })?;
            load_image(
                file,
                self.upload
                    .as_ref()
                    .is_some_and(|upload| !upload.options.enabled()),
                en,
            )?
        };
        self.check_cancelled()?;
        let original = payload_detail(&payload, en)?;
        if let Some(upload) = &self.upload {
            let prepared = upload.options.prepare(&payload, en)?;
            self.check_cancelled()?;
            let url = s3::upload(
                &upload.settings,
                &upload.keys.0,
                &upload.keys.1,
                &prepared,
                en,
            )?;
            if !self.stop.load(Ordering::Acquire) {
                self.cache.remember_upload(&url, &prepared);
            }
            return Ok(Outcome {
                url: Some(url),
                detail: format!(
                    "{} · {}",
                    tr_image(en, "已上传", "Uploaded"),
                    format_bytes(prepared.bytes.len() as u64)
                ),
                ..Default::default()
            });
        }
        match self.task {
            Action::Check => Ok(Outcome {
                detail: original,
                ..Default::default()
            }),
            Action::Download => self.save(&payload, original),
            Action::Copy | Action::Preview => {
                let edited = self.edit.process(&payload, en)?;
                let detail = format!(
                    "{} × {} · {} → {} × {} · {} · {}",
                    edited.original.0,
                    edited.original.1,
                    format_bytes(payload.bytes.len() as u64),
                    edited.size.0,
                    edited.size.1,
                    edited.payload.format.ext().to_ascii_uppercase(),
                    format_bytes(edited.payload.bytes.len() as u64)
                );
                if self.task == Action::Copy {
                    return self.save(&edited.payload, detail);
                }
                let format = match edited.payload.format {
                    MediaFormat::Jpeg => gpui_kit::ImageFormat::Jpeg,
                    MediaFormat::Webp => gpui_kit::ImageFormat::Webp,
                    _ => gpui_kit::ImageFormat::Png,
                };
                Ok(Outcome {
                    preview: Some(Arc::new(Image::from_bytes(format, edited.payload.bytes))),
                    detail,
                    ..Default::default()
                })
            }
            _ => unreachable!("invalid image task"),
        }
    }
}

impl Workbench {
    fn start_image_cleanup(
        &mut self,
        task: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let en = self.prefs.language.is_english();
        let panel = self.image_tools.panel.as_ref().unwrap();
        if self.image_drops.has_pending() {
            return Err(tr_image(
                en,
                "请先处理上传队列里的图片。",
                "Finish pending uploads before cleanup.",
            )
            .into());
        }
        let root = self
            .folder_root
            .as_deref()
            .filter(|_| self.folder_root == panel.workspace)
            .ok_or_else(|| {
                tr_image(
                    en,
                    "请先打开工作区文件夹。",
                    "Open a workspace folder first.",
                )
            })?;
        let root = root.to_owned();
        let folder = self.prefs.assets_subdir.clone();
        let mut snapshots = Vec::new();
        if task != Action::Restore {
            let mut budget = 128usize * 1024 * 1024;
            for tab in &self.tabs {
                let editor = tab.writer.read(cx);
                for text in std::iter::once(editor.markdown_source())
                    .chain(editor.draft_assets.iter().map(String::as_str))
                {
                    budget = budget.checked_sub(text.len()).ok_or_else(|| {
                        tr_image(
                            en,
                            "已打开文稿过大，无法安全清理。",
                            "Open documents exceed the cleanup safety limit.",
                        )
                    })?;
                    snapshots.push(text.to_owned());
                }
            }
        }
        let selection = panel
            .selected
            .iter()
            .filter_map(|&i| panel.inventory.as_ref()?.items.get(i).cloned())
            .collect::<Vec<_>>();
        let last = self.image_tools.archive.clone();
        if task == Action::Archive && selection.is_empty() {
            return Err(tr_image(en, "请先勾选图片。", "Select images first.").into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.image_tools.running = Some(Running {
            task,
            stop: stop.clone(),
            done: 0,
            total: 0,
        });
        cx.notify();
        cx.spawn_in(window, async move |this,cx| {
            let cancel = stop.clone();
            let outcome = cx.background_executor().spawn(async move {
                let mut scope = cleanup::Workspace::new(&root, &folder, en)?;
                for text in snapshots {
                    if cancel.load(Ordering::Acquire) {
                        return Err(tr_image(en, "已停止。", "Stopped.").to_owned());
                    }
                    scope.protect(&text);
                }
                match task {
                    Action::Scan => scope.scan(&cancel).map(Housekeeping::Scan),
                    Action::Archive => scope.archive(&selection, &cancel).map(Housekeeping::Archive),
                    Action::Restore => match last {
                        Some(archive) => scope.restore(&archive, &cancel).map(Housekeeping::Restore),
                        None => Err(tr_image(en, "没有可恢复的归档。", "No archive available.").into()),
                    },
                    _ => unreachable!(),
                }
            }).await;
            let _ = cx.update(|_, c| {
                let _ = this.update(c, |wb,c| {
                    if !wb.image_tools.owns(&stop) { return; }
                    wb.image_tools.running = None;
                    let Some(panel) = &mut wb.image_tools.panel else { return };
                    panel.reset_list();
                    panel.inventory = None;
                    let (tone, message) = match outcome {
                        Err(error) => (FeedbackTone::Error, error),
                        Ok(Housekeeping::Scan(result)) => {
                            let count = result.items.len();
                            let docs = result.documents;
                            panel.inventory = Some(result);
                            (FeedbackTone::Info, if en {
                                format!("Checked {} and all open tabs. Found {}.",
                                    en_count(docs, "file", "files"),
                                    en_count(count, "unreferenced image", "unreferenced images"))
                            } else {
                                format!("已核对 {docs} 个文件和所有已打开标签页，发现 {count} 张未引用图片。")
                            })
                        }
                        Ok(Housekeeping::Archive(archive)) => {
                            let moved = archive.items.len();
                            let skipped = archive.skipped;
                            let folder = display_path(&archive.dir);
                            if moved > 0 { wb.image_tools.archive = Some(archive); }
                            let tone = if skipped > 0 { FeedbackTone::Warning } else { FeedbackTone::Success };
                            let msg = if en {
                                format!("Archived {moved}. Left {skipped} unchanged.")
                            } else {
                                format!("已归档 {moved} 张，保留 {skipped} 张。")
                            };
                            (tone, if moved > 0 { format!("{msg} {folder}") } else { msg })
                        }
                        Ok(Housekeeping::Restore(archive)) => {
                            if archive.items.is_empty() {
                                wb.image_tools.archive = None;
                                (FeedbackTone::Success, tr_image(en, "上次归档已恢复。", "Last archive restored.").to_owned())
                            } else {
                                wb.image_tools.archive = Some(archive);
                                (FeedbackTone::Warning, tr_image(en, "部分文件未恢复，原位置已有文件或不可写。", "Some files were left in the archive to avoid overwriting existing files.").to_owned())
                            }
                        }
                    };
                    wb.image_notice(tone, message, c);
                });
            });
        }).detach();
        Ok(())
    }

    pub(super) fn image_action(
        &mut self,
        task: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlay != OverlayKind::ImageTools || self.image_tools.has_pending() {
            return;
        }
        let Some(panel) = &mut self.image_tools.panel else {
            return;
        };
        if panel.confirm != Some(task) && !matches!(task, Action::Scan | Action::Preview) {
            let en = self.prefs.language.is_english();
            let valid = match task {
                Action::Replace => panel.prefixes(en, cx).map(|_| ()),
                Action::Copy => panel.edit(en, cx).map(|_| ()),
                Action::Upload | Action::Migrate => s3::validate(&self.prefs.s3, en),
                _ => Ok(()),
            };
            if let Err(error) = valid {
                self.image_notice(FeedbackTone::Error, error, cx);
                return;
            }
            panel.confirm = Some(task);
            panel.notice = None;
            window.focus(&self.wb_focus, cx);
            cx.notify();
            return;
        }
        panel.confirm = None;
        panel.notice = None;
        if task == Action::Preview {
            panel.preview = None;
        }
        let result = if matches!(task, Action::Archive | Action::Scan | Action::Restore) {
            self.start_image_cleanup(task, window, cx)
        } else {
            self.start_image_batch(task, window, cx)
        };
        if let Err(err) = result {
            self.image_notice(FeedbackTone::Error, err, cx);
        }
    }

    fn start_image_batch(
        &mut self,
        task: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let en = self.prefs.language.is_english();
        let panel = self.image_tools.panel.as_ref().unwrap();
        if !panel.target.unchanged(self, cx, task.mutates()) {
            return Err(tr_image(
                en,
                "请在可编辑的原文稿里重新打开图片管理。",
                "Reopen image tools in the original editable document.",
            )
            .into());
        }
        let mut groups = group_rows(&panel.pictures, &panel.selected, task);
        if groups.is_empty() {
            return Err(tr_image(en, "请选择适用的图片。", "Select a matching image.").into());
        }
        if task == Action::Preview {
            groups.truncate(1);
        }
        let upload = if matches!(task, Action::Upload | Action::Migrate) {
            s3::validate(&self.prefs.s3, en)?;
            Some(Upload {
                settings: self.prefs.s3.clone(),
                keys: self.s3_keys(&self.prefs.s3)?,
                options: UploadOptions::saved(&self.prefs),
            })
        } else {
            None
        };
        let prefixes = (task == Action::Replace)
            .then(|| panel.prefixes(en, cx))
            .transpose()?;
        let edit = if matches!(task, Action::Preview | Action::Copy) {
            panel.edit(en, cx)?
        } else {
            raster::Edit::default()
        };
        for group in &mut groups {
            if !crate::desktop::media::is_allowed_remote_url(&group.url)
                || matches!(task, Action::Copy | Action::Preview)
            {
                group.file = panel
                    .target
                    .preview(&group.url, &self.image_cache)
                    .map(|path| ImageFile::capture(&path));
            }
        }
        let stop = Arc::new(AtomicBool::new(false));
        let mut job = Job {
            task,
            edit,
            prefixes,
            upload,
            en,
            stop: stop.clone(),
            base: panel.target.base().to_owned(),
            draft: panel.target.path.is_none(),
            folder: self.prefs.assets_subdir.clone(),
            cache: self.image_cache.clone(),
            web: None,
        };
        let source = panel.target.source.clone();
        let pictures = panel.pictures.clone();
        self.image_tools.running = Some(Running {
            task,
            stop: stop.clone(),
            done: 0,
            total: groups.len(),
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let mut batch = Batch::default();
            for group in groups {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let (worker, rows, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let result = job.process(&group);
                        (job, group.rows, result)
                    })
                    .await;
                job = worker;
                batch.report(rows, result);
                if cx
                    .update(|_, c| {
                        this.update(c, |wb, c| {
                            if let Some(running) = &mut wb.image_tools.running
                                && Arc::ptr_eq(&running.stop, &stop)
                            {
                                running.done += 1;
                                c.notify();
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
            drop(job);
            if !batch.changes.is_empty() {
                batch = cx
                    .background_executor()
                    .spawn(async move {
                        batch.prepare(&source, &pictures);
                        batch
                    })
                    .await;
            }
            let _ = cx.update(|w, c| {
                let _ = this.update(c, |wb, c| {
                    if !wb.image_tools.owns(&stop) {
                        return;
                    }
                    wb.image_tools.running = None;
                    wb.finish_image_batch(batch, stop.load(Ordering::Acquire), w, c);
                });
            });
        })
        .detach();
        Ok(())
    }

    pub(super) fn finish_image_batch(
        &mut self,
        mut batch: Batch,
        stopped: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let en = self.prefs.language.is_english();
        let Some(panel) = self.image_tools.panel.as_ref() else {
            return;
        };
        let count = batch.results.len();
        let failed = batch
            .results
            .iter()
            .filter(|(_, result)| result.is_err())
            .count();
        let applied = batch.changes.len();
        if applied > 0 {
            let updated = if !stopped
                && self.overlay == OverlayKind::ImageTools
                && panel.target.unchanged(self, cx, true)
            {
                batch.prepared.take().and_then(|(markdown, pictures)| {
                    self.apply_tool_edit(markdown, window, cx)
                        .then_some(pictures)
                })
            } else {
                None
            };
            let Some(pictures) = updated else {
                let message = if batch.prepared.is_some() {
                    tr_image(
                        en,
                        "文稿未更改。可复制处理结果，或将已完成的部分应用到原文稿。",
                        "Document unchanged. Copy the addresses or apply the completed results to the original document.",
                    )
                } else {
                    tr_image(
                        en,
                        "无法安全替换链接，文稿未更改。请复制已生成的地址。",
                        "Could not safely update links. Copy the generated addresses. The document is unchanged.",
                    )
                };
                let panel = self.image_tools.panel.as_mut().unwrap();
                panel.pending = Some(batch);
                self.image_notice(FeedbackTone::Warning, message, cx);
                return;
            };
            if !batch.drafts.is_empty() {
                self.tabs[self.active_tab].writer.update(cx, |writer, _| {
                    writer.draft_assets.append(&mut batch.drafts);
                });
            }
            if let Some(target) = Target::current(self, cx) {
                let panel = self.image_tools.panel.as_mut().unwrap();
                panel.pictures = Arc::new(pictures);
                panel.target = target;
                panel.selected.clear();
                panel.preview = None;
            }
        }
        let panel = self.image_tools.panel.as_mut().unwrap();
        let first_error = batch
            .results
            .iter()
            .find_map(|(_, res)| res.as_ref().err().cloned());
        if let Some(preview) = batch.preview.take()
            && !stopped
        {
            panel.preview = Some(preview);
            panel.notice = None;
            cx.notify();
            return;
        }
        for (index, message) in batch.results {
            if applied > 0 && message.is_err() {
                panel.selected.insert(index);
            }
            if let Some(cell) = panel.messages.get_mut(index) {
                *cell = Some(message);
            }
        }
        let notice = if stopped {
            tr_image(en, "已停止。", "Stopped.").to_owned()
        } else if let Some(err) = first_error {
            if en {
                format!("{} succeeded, {failed} failed. {err}", count - failed)
            } else {
                format!("成功 {} 项，失败 {failed} 项。{err}", count - failed)
            }
        } else if applied > 0 {
            if en {
                format!("Updated {applied} image links. One undo restores the original links.")
            } else {
                format!("已更新 {applied} 处图片地址，关闭后可一次撤销。")
            }
        } else if en {
            format!("{count} checked.")
        } else {
            format!("已检查 {count} 项。")
        };
        let tone = if failed > 0 || stopped {
            FeedbackTone::Warning
        } else {
            FeedbackTone::Success
        };
        self.image_notice(tone, notice, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn local_job(root: &Path, task: Action) -> Job {
        Job {
            task,
            edit: raster::Edit::default(),
            prefixes: None,
            upload: None,
            base: root.to_owned(),
            folder: "my assets".into(),
            draft: true,
            cache: RemoteImageCache::new(true),
            web: None,
            stop: Arc::new(AtomicBool::new(false)),
            en: true,
        }
    }

    #[test]
    fn uploads_group_only_selected_local_sources_and_relink_one_transaction() {
        let source = "![小图|320](shared.png)\n\n![封面|640](shared.png)\n\n![保留](shared.png)\n\n![坏图](missing.png)\n\n![外链](https://old.example/a.png)\n";
        let images = refs::collect(source).unwrap();
        let selection = BTreeSet::from([0, 1, 3, 4]);
        let groups = group_rows(&images, &selection, Action::Upload);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].url, "shared.png");
        assert_eq!(groups[0].rows, [0, 1]);
        assert_eq!(groups[1].rows, [3]);
        let remote = group_rows(&images, &selection, Action::Migrate);
        assert_eq!(remote.len(), 1);
        assert_eq!(remote[0].rows, [4]);
        let mut batch = Batch::default();
        let url = "https://new.example/pic.webp";
        batch.report(
            groups[0].rows.clone(),
            Ok(Outcome {
                url: Some(url.into()),
                ..Default::default()
            }),
        );
        batch.report(groups[1].rows.clone(), Err("file missing".into()));
        assert_eq!(batch.results.len(), 3);
        assert_eq!(batch.changes.len(), 2);
        batch.prepare(source, &images);
        let (edited, _) = batch.prepared.unwrap();
        assert_eq!(edited, source.replacen("shared.png", url, 2));
        let mut engine = crate::prose_engine::ProseEngine::from_markdown(source);
        let original = engine.doc().clone();
        assert!(engine.replace_markdown(&edited));
        assert_eq!(engine.to_markdown(), edited);
        assert!(engine.undo());
        assert_eq!(engine.to_markdown(), source);
        assert_eq!(engine.doc(), &original);
        let restored = refs::collect(&engine.to_markdown()).unwrap();
        assert_eq!(restored.len(), images.len());
        for (before, after) in images.iter().zip(restored) {
            assert_eq!(before.url, after.url);
            assert_eq!(before.caption, after.caption);
        }
        assert!(!engine.undo());
        assert!(engine.redo());
        assert_eq!(engine.to_markdown(), edited);
    }

    #[test]
    fn partial_results_follow_document_order_even_when_repeated_urls_are_grouped() {
        let source = "![a](a.png) ![b](b.png) ![c](a.png) ![d](d.png)";
        let pictures = refs::collect(source).unwrap();
        let mut batch = Batch::default();
        for (rows, url) in [(vec![0, 2], "a.webp"), (vec![1], "b.webp")] {
            batch.report(
                rows,
                Ok(Outcome {
                    url: Some(url.into()),
                    ..Default::default()
                }),
            );
        }
        batch.prepare(source, &pictures);
        assert_eq!(
            batch.changes.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        let (text, restored) = batch.prepared.unwrap();
        assert_eq!(text, "![a](a.webp) ![b](b.webp) ![c](a.webp) ![d](d.png)");
        assert_eq!(restored[3].url, "d.png");
    }

    #[test]
    fn changing_hosts_preserves_path_boundaries_and_skips_signed_urls() {
        let from = trimmed_url("https://OLD.example/book/").unwrap();
        let to = trimmed_url("https://new.example/img/").unwrap();
        assert_eq!(
            rewrite("https://old.example/book/a%20b.png", &from, &to).as_deref(),
            Some("https://new.example/img/a%20b.png")
        );
        for source in [
            "https://old.example/bookcase/a.png",
            "https://old.example/book/p.png?private=1",
            "https://old.example/book/p.png#private",
            "https://old.example.net/book/p.png",
            "https://old.example/book/../p.png",
            "https://id:secret@old.example/book/p.png",
            "https://old.example/book/",
            "http://old.example/book/p.png",
        ] {
            assert!(rewrite(source, &from, &to).is_none(), "{source}");
        }
        for url in [
            "",
            "http://host/",
            "file:///etc/test",
            "https://id@host",
            "https://host?key=secret",
            "https://host\\path",
        ] {
            assert!(trimmed_url(url).is_none());
        }
    }

    #[test]
    fn preview_and_checks_never_write_copies_and_editing_preserves_draft_files() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("image.png");
        image::RgbaImage::new(12, 8).save(&src).unwrap();
        let original = fs::read(&src).unwrap();
        let group = Group {
            url: "image.png".into(),
            rows: vec![0, 1],
            file: Some(ImageFile::capture(&src)),
        };
        let mut job = local_job(root.path(), Action::Check);
        let check = job.process(&group).unwrap();
        assert!(check.detail.contains("12 × 8"));
        assert!(check.url.is_none());
        job.task = Action::Preview;
        job.edit.turns = 1;
        job.edit.output.webp = true;
        job.edit.output.max_width = 4;
        let preview = job.process(&group).unwrap();
        assert!(preview.preview.is_some() && preview.url.is_none());
        assert!(!root.path().join(&job.folder).exists());
        job.task = Action::Copy;
        let result = job.process(&group).unwrap();
        let url = result.url.as_deref().unwrap();
        assert!(url.starts_with("my%20assets/"));
        assert!(url.ends_with(".webp"));
        let path = crate::export::decode_image_path(url);
        assert_eq!(result.draft.as_ref(), Some(&path));
        assert_eq!(
            image::image_dimensions(root.path().join(path)).unwrap(),
            (4, 6)
        );
        assert_eq!(fs::read(&src).unwrap(), original);
        let mut batch = Batch::default();
        batch.report(group.rows, Ok(result));
        assert_eq!(batch.changes.len(), 2);
        assert_eq!(batch.drafts.len(), 1);
    }

    #[test]
    fn cancelled_requests_skip_fetches_and_invalid_inputs_do_not_write() {
        let root = tempfile::tempdir().unwrap();
        let mut job = local_job(root.path(), Action::Download);
        let mut group = Group {
            url: "https://127.0.0.1/picture.png".into(),
            rows: vec![0],
            file: None,
        };
        job.stop.store(true, Ordering::Release);
        assert!(matches!(job.process(&group), Err(err) if err == "Stopped."));
        assert!(job.web.is_none());
        job.stop.store(false, Ordering::Release);
        assert!(matches!(job.process(&group), Err(err) if err.contains("private URL")));
        job.task = Action::Copy;
        let path = root.path().join("bad.png");
        fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
        group.url = "bad.png".into();
        group.file = Some(ImageFile::capture(&path));
        assert!(job.process(&group).is_err());
        image::RgbaImage::new(4, 4).save(&path).unwrap();
        assert!(job.process(&group).is_err());
        assert!(!root.path().join(&job.folder).exists());
        job.folder = "../assets".into();
        group.file = Some(ImageFile::capture(&path));
        assert!(job.process(&group).is_err());
    }
}
