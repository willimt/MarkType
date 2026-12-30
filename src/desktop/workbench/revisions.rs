//! Local text checkpoints live outside the workspace. A restore edits the
//! current buffer, never the file on disk. No images or credentials are copied.
use super::*;
use crate::desktop::ui::{ButtonScale, UiSwitch};
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::time::SystemTime;

const MAX_VERSIONS: usize = 30;
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ROWS: usize = 240;

#[derive(Clone)]
struct Version {
    file: PathBuf,
    time: String,
    len: u64,
    hash: String,
}
#[derive(Default)]
pub(super) struct Revisions {
    tab_id: usize,
    list: Vec<Version>,
    index: usize,
    old: Option<String>,
    diff: Vec<(bool, String)>,
    error: Option<String>,
    confirming: bool,
    loading: Option<std::sync::Arc<()>>,
}

fn history_dir(base: &Path, doc: &Path) -> PathBuf {
    let key = crate::preferences::workspace_path_key(doc);
    base.join("history").join(hex::encode(Sha256::digest(
        key.as_os_str().as_encoded_bytes(),
    )))
}

fn list(dir: &Path) -> io::Result<Vec<Version>> {
    let mut versions = Vec::new();
    if !dir.try_exists()? {
        return Ok(versions);
    }
    if dir.symlink_metadata()?.file_type().is_symlink()
        || dir.parent().is_some_and(Path::is_symlink)
    {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    for file in fs::read_dir(dir)? {
        let file = file?;
        if !file.file_type()?.is_file() {
            continue;
        }
        let path = file.path();
        let Some((stamp, hash)) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".mdv"))
            .and_then(|n| n.split_once('-'))
        else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(stamp) = stamp.parse::<u64>() else {
            continue;
        };
        let Some(time) = chrono::DateTime::from_timestamp_micros(stamp as i64) else {
            continue;
        };
        versions.push(Version {
            time: time
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string(),
            len: file.metadata()?.len(),
            hash: hash.to_owned(),
            file: path,
        });
    }
    versions.sort_by(|a, b| b.file.cmp(&a.file));
    Ok(versions)
}

fn move_history(from: &Path, to: &Path) -> io::Result<()> {
    let versions = list(from)?;
    if versions.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    list(to)?;
    for version in versions {
        let dest = to.join(version.file.file_name().ok_or(io::ErrorKind::InvalidData)?);
        if !dest.try_exists()? {
            crate::desktop::files::move_no_replace(&version.file, &dest)?;
        }
    }
    let _ = fs::remove_dir(from);
    prune(&list(to)?, 0, 0)
}

fn read_version(v: &Version) -> Result<String, String> {
    let loaded = read_markdown_file(&v.file).map_err(|e| e.to_string())?;
    if loaded.snapshot.sha256_hex != v.hash {
        return Err("SHA-256 mismatch".into());
    }
    let mut source = loaded.text;
    if loaded.snapshot.byte_len > source.len() as u64 {
        source.insert(0, '\u{feff}');
    }
    Ok(source)
}

fn record(dir: &Path, source: &str) -> Result<(), String> {
    let io_err = |e: io::Error| e.to_string();
    if dir.parent().is_some_and(Path::is_symlink) || dir.is_symlink() {
        return Err("Invalid history directory".into());
    }
    fs::create_dir_all(dir).map_err(io_err)?;
    let hash = hex::encode(Sha256::digest(source.as_bytes()));
    let existing = list(dir).map_err(io_err)?;
    if existing
        .first()
        .is_some_and(|v| v.hash == hash && read_version(v).is_ok())
    {
        return prune(&existing, 0, 0).map_err(io_err);
    }
    let micros = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros();
    let name = dir.join(format!("{micros:020}-{hash}.mdv"));
    crate::storage::save_as_new_file(&name, source, false).map_err(|e| e.to_string())?;
    prune(&existing, source.len() as u64, 1).map_err(io_err)
}

fn prune(existing: &[Version], mut total: u64, reserved: usize) -> io::Result<()> {
    for (i, v) in existing.iter().enumerate() {
        total = total.saturating_add(v.len);
        if i + reserved >= MAX_VERSIONS || total > MAX_BYTES {
            match fs::remove_file(&v.file) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

// Compare changed lines only. Limit the LCS table and displayed text so a
// large pasted block cannot stall the dialog or allocate a quadratic buffer.
pub(super) fn differences(before: &str, after: &str) -> Vec<(bool, String)> {
    let mut rows = vec![];
    let prefix = before
        .split_inclusive('\n')
        .zip(after.split_inclusive('\n'))
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum::<usize>();
    let tail_a = &before[prefix..];
    let tail_b = &after[prefix..];
    let suffix = tail_a
        .split_inclusive('\n')
        .rev()
        .zip(tail_b.split_inclusive('\n').rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum::<usize>();
    let a: Vec<_> = tail_a[..tail_a.len() - suffix]
        .split_inclusive('\n')
        .take(1025)
        .collect();
    let b: Vec<_> = tail_b[..tail_b.len() - suffix]
        .split_inclusive('\n')
        .take(1025)
        .collect();
    // Intern each line once. Repeated long lines would otherwise require
    // a full byte comparison in each of the million possible LCS cells.
    let mut ids = std::collections::HashMap::new();
    for &line in a.iter().chain(&b) {
        let id = ids.len();
        ids.entry(line).or_insert(id);
    }
    let ai: Vec<_> = a.iter().map(|line| ids[line]).collect();
    let bi: Vec<_> = b.iter().map(|line| ids[line]).collect();
    let stride = b.len() + 1;
    let mut table = vec![0u16; (a.len() + 1) * stride];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let pos = i * stride + j;
            table[pos] = if ai[i] == bi[j] {
                table[pos + stride + 1] + 1
            } else {
                table[pos + stride].max(table[pos + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while (i < a.len() || j < b.len()) && rows.len() < MAX_ROWS {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        let pos = i * stride + j;
        let add = i == a.len() || (j < b.len() && table[pos + 1] > table[pos + stride]);
        let line = if add {
            j += 1;
            b[j - 1]
        } else {
            i += 1;
            a[i - 1]
        };
        let mut shown: String = line
            .trim_end_matches(['\n', '\r'])
            .chars()
            .take(450)
            .collect();
        if shown.len() < line.trim_end_matches(['\n', '\r']).len() {
            shown.push('…');
        }
        rows.push((add, shown));
    }
    rows
}

impl Workbench {
    pub(super) fn move_revision_history(&mut self, old: &Path, new: &Path, cx: &mut Context<Self>) {
        // An in-flight reference snapshot may still contain pre-rename paths.
        self.tools.reference_ticket = None;
        self.tools.reference = None;
        if self.preview {
            return;
        }
        let from = history_dir(&self.app_data_dir, old);
        let to = history_dir(&self.app_data_dir, new);
        if from != to && from.exists() && move_history(&from, &to).is_err() {
            self.show_toast(
                FeedbackTone::Warning,
                self.tool_text(
                    "部分历史版本仍保留在原路径下",
                    "Some versions remain under the previous path",
                ),
                cx,
            );
        }
    }
    pub(super) fn archive_original(&mut self, path: &Path, prior: &str, cx: &mut Context<Self>) {
        if self.preview || !self.prefs.local_history {
            return;
        }
        if let Err(e) = record(&history_dir(&self.app_data_dir, path), prior) {
            let label = self.tool_text(
                "文稿已保存，历史版本写入失败",
                "Saved, but could not record local history",
            );
            self.show_toast(FeedbackTone::Warning, format!("{label} · {e}"), cx);
        }
    }

    pub(super) fn open_revisions(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let mut state = Revisions {
            tab_id: tab.id,
            ..Default::default()
        };
        if !self.preview
            && let Some(path) = tab.path.as_deref()
        {
            match list(&history_dir(&self.app_data_dir, path)) {
                Ok(items) => state.list = items,
                Err(e) => state.error = Some(e.to_string()),
            }
        }
        self.revisions = state;
        self.overlay = OverlayKind::Revisions;
        if !self.revisions.list.is_empty() {
            self.select_revision(0, cx);
        }
        cx.notify();
    }

    fn select_revision(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(v) = self.revisions.list.get(idx) else {
            return;
        };
        let Some(tab) = self
            .tabs
            .get(self.active_tab)
            .filter(|t| t.id == self.revisions.tab_id)
        else {
            return;
        };
        self.revisions.index = idx;
        self.revisions.confirming = false;
        self.revisions.old = None;
        self.revisions.diff.clear();
        self.revisions.error = None;
        let ticket = std::sync::Arc::new(());
        self.revisions.loading = Some(ticket.clone());
        let version = v.clone();
        let current = tab.writer.read(cx).markdown_source().to_owned();
        cx.spawn(async move |wb, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    read_version(&version).map(|old| {
                        let diff = differences(&old, &current);
                        (old, diff)
                    })
                })
                .await;
            let _ = wb.update(cx, |wb, c| {
                if !wb
                    .revisions
                    .loading
                    .as_ref()
                    .is_some_and(|t| std::sync::Arc::ptr_eq(&ticket, t))
                {
                    return;
                }
                wb.revisions.loading = None;
                match result {
                    Ok((old, diff)) => {
                        wb.revisions.old = Some(old);
                        wb.revisions.diff = diff;
                    }
                    Err(e) => wb.revisions.error = Some(e),
                }
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn checkpoint_current(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self
            .tabs
            .get(self.active_tab)
            .filter(|t| t.id == self.revisions.tab_id)
        else {
            return;
        };
        let Some(p) = t.path.as_deref() else { return };
        if self.preview {
            return;
        }
        if let Err(e) = record(
            &history_dir(&self.app_data_dir, p),
            t.writer.read(cx).markdown_source(),
        ) {
            self.revisions.error = Some(e);
            cx.notify();
            return;
        }
        self.open_revisions(w, cx);
    }

    fn restore_revision(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.id == self.revisions.tab_id)
        {
            return;
        }
        if let Some(old) = self.revisions.old.take() {
            let tab = &self.tabs[self.active_tab];
            // Preserve the first boundary across consecutive restores.
            let start_guard = !tab.needs_manual_save(cx);
            if self.apply_tool_edit(old.clone(), w, cx) {
                if start_guard {
                    let tab = &mut self.tabs[self.active_tab];
                    tab.restore_guard = Some(tab.writer.update(cx, |v, _| {
                        save::RestoreGuard::after_restore(&mut v.editor.document, &mut v.prose)
                    }));
                }
                self.revisions = Revisions::default();
                self.close_tools(w, cx);
                self.show_toast(
                    FeedbackTone::Info,
                    self.tool_text(
                        "已恢复到编辑器。按 Ctrl+S 写入文件，或按 Ctrl+Z 撤销恢复。",
                        "Restored in the editor. Press Ctrl+S to save or Ctrl+Z to undo.",
                    ),
                    cx,
                );
            } else {
                self.revisions.old = Some(old);
            }
        }
    }

    fn clear_revisions(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.revisions.confirming {
            self.revisions.confirming = true;
            cx.notify();
            return;
        }
        for v in &self.revisions.list {
            if let Err(e) = fs::remove_file(&v.file) {
                self.revisions.error = Some(e.to_string());
                cx.notify();
                return;
            }
        }
        self.open_revisions(w, cx);
    }

    pub(super) fn render_revisions(
        &self,
        pal: Palette,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> UiDialog {
        let state = &self.revisions;
        let enabled = self.prefs.local_history;
        let tab = self
            .tabs
            .get(self.active_tab)
            .filter(|t| t.id == state.tab_id);
        let named = tab.is_some_and(|t| t.path.is_some()) && !self.preview;
        let can_restore = tab.is_some_and(|t| {
            !t.writer.read(cx).read_only
                && state
                    .old
                    .as_deref()
                    .is_some_and(|old| old != t.writer.read(cx).markdown_source())
        });
        let host = cx.entity();
        let toggle = cx.entity();
        let mut dialog = UiDialog::new(
            "history",
            self.tool_text("本地版本历史", "Local history"),
            pal,
        )
        .width(828.)
        .on_dismiss(move |w, c| host.update(c, |wb, c| wb.close_tools(w, c)))
        .child(
            div().flex().items_center().gap(px(16.))
                .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(rgb(pal.muted)).child(
                    self.tool_text(
                        "保存时在本机保留上一版正文。每个文件最多 30 版、64 MiB，不含图片附件。",
                        "Keep the previous text on save. Up to 30 versions or 64 MiB per file, excluding images.",
                    ),
                ))
                .child(UiSwitch::new("history-auto", enabled)
                    .label(self.tool_text("自动记录历史", "Record history"))
                    .on_toggle(move |enabled, _, c| {
                        toggle.update(c, |wb, c| {
                            wb.prefs.local_history = enabled;
                            wb.persist_prefs();
                            c.notify();
                        });
                    })),
        );
        if let Some(err) = state.error.as_ref() {
            dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Error, err.clone(), pal));
        }
        if !named || state.list.is_empty() {
            dialog = dialog.child(div().text_color(rgb(pal.muted)).child(if named {
                self.tool_text(
                    "还没有历史版本。可先记录当前内容。",
                    "No versions yet. Capture the current text to start.",
                )
            } else {
                self.tool_text(
                    "保存为本地文件后即可创建版本。预览窗口不记录历史。",
                    "Save to a local file to start recording history. History is disabled in preview windows.",
                )
            }));
        } else {
            let mut picks = div()
                .id("version-list")
                .w(px(200.))
                .h_full()
                .flex_shrink_0()
                .overflow_y_scroll();
            for (idx, v) in state.list.iter().enumerate() {
                picks = picks.child(
                    div().mb(px(4.)).child(
                        UiButton::new(("v", idx), v.time.clone(), pal)
                            .full_width()
                            .tone(if idx == state.index {
                                ButtonTone::Primary
                            } else {
                                ButtonTone::Ghost
                            })
                            .on_click(cx.listener(move |wb, _, _, c| wb.select_revision(idx, c))),
                    ),
                );
            }
            let mut diff = div()
                .id("diff")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .text_size(px(13.))
                .p(px(8.))
                .child(
                    div()
                        .mb(px(8.))
                        .text_color(rgb(pal.muted))
                        .child(self.tool_text(
                            "− 选中版本   + 当前文稿   ·   显示前 240 处差异",
                            "− Version   + Current   ·   First 240 changes",
                        )),
                );
            if state.loading.is_some() {
                diff = diff.child(self.tool_text("正在比较…", "Comparing…"));
            }
            if state.diff.is_empty()
                && let Some(old) = state.old.as_ref()
            {
                diff = diff
                    .child(
                        div()
                            .text_color(rgb(pal.muted))
                            .child(self.tool_text("内容相同", "Unchanged")),
                    )
                    .child(old.chars().take(2400).collect::<String>());
            }
            for (add, line) in &state.diff {
                let color = if *add { pal.success } else { pal.danger };
                diff = diff.child(
                    div()
                        .px(px(6.))
                        .py(px(3.))
                        .bg(Palette::hsla_alpha(color, 0.09))
                        .child(format!("{} {line}", if *add { "+" } else { "−" })),
                );
            }
            dialog = dialog
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .h(px(
                            (f32::from(window.viewport_size().height) - 312.).clamp(148., 340.)
                        ))
                        .child(picks)
                        .child(diff),
                )
                .footer_action(
                    UiButton::new(
                        "clear-history",
                        if state.confirming {
                            self.tool_text(
                                "确认删除此文稿的全部历史",
                                "Confirm removal of all versions",
                            )
                        } else {
                            self.tool_text("清空历史", "Clear history")
                        },
                        pal,
                    )
                    .tone(if state.confirming {
                        ButtonTone::Danger
                    } else {
                        ButtonTone::Ghost
                    })
                    .on_click(cx.listener(|wb, _, w, c| wb.clear_revisions(w, c))),
                );
        }
        dialog
            .footer_action(
                UiButton::new("history-close", self.tool_text("关闭", "Close"), pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, w, c| wb.close_tools(w, c))),
            )
            .footer_action(
                UiButton::new(
                    "checkpoint",
                    self.tool_text("记录当前版本", "Capture now"),
                    pal,
                )
                .disabled(!named)
                .scale(ButtonScale::Sm)
                .on_click(cx.listener(|wb, _, w, c| wb.checkpoint_current(w, c))),
            )
            .footer_action(
                UiButton::new(
                    "restore",
                    self.tool_text("恢复到编辑器", "Restore in editor"),
                    pal,
                )
                .disabled(!can_restore)
                .tone(ButtonTone::Primary)
                .on_click(cx.listener(|wb, _, w, c| wb.restore_revision(w, c))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkpoint_is_deduplicated_scoped_and_verified() {
        let d = tempfile::tempdir().unwrap();
        let path = history_dir(d.path(), Path::new("folder/稿.md"));
        assert_ne!(path, history_dir(d.path(), Path::new("other/稿.md")));
        for _ in 0..2 {
            record(&path, "河畔\r\n").unwrap();
        }
        let versions = list(&path).unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(read_version(&versions[0]).unwrap(), "河畔\r\n");
        fs::write(&versions[0].file, "changed").unwrap();
        assert!(read_version(&versions[0]).is_err());
    }

    #[test]
    fn history_keeps_a_bounded_set_of_versions_and_leaves_unrelated_files() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("doc");
        for i in 0..MAX_VERSIONS + 4 {
            record(&path, &format!("version {i}")).unwrap();
        }
        fs::write(path.join("note.txt"), "mine").unwrap();
        record(&path, "latest").unwrap();
        assert_eq!(list(&path).unwrap().len(), MAX_VERSIONS);
        assert!(path.join("note.txt").exists());
    }

    #[test]
    fn merged_histories_keep_the_same_retention_limit() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        let b = d.path().join("b");
        for i in 0..(MAX_VERSIONS + 4) {
            record(if i % 2 == 0 { &a } else { &b }, &format!("v{i}")).unwrap();
        }
        move_history(&a, &b).unwrap();
        assert_eq!(list(&b).unwrap().len(), MAX_VERSIONS);
    }

    #[test]
    fn rename_merges_history_and_preserves_bom_and_unrelated_files() {
        let dir = tempfile::tempdir().unwrap();
        let before = dir.path().join("before");
        let after = dir.path().join("after");
        record(&before, "\u{feff}旧文稿\r\n").unwrap();
        fs::write(before.join("other.txt"), "not a snapshot").unwrap();
        record(&after, "other version").unwrap();
        move_history(&before, &after).unwrap();
        assert_eq!(
            fs::read_to_string(before.join("other.txt")).unwrap(),
            "not a snapshot"
        );
        let versions = list(&after).unwrap();
        assert_eq!(versions.len(), 2);
        assert!(
            versions
                .iter()
                .any(|v| read_version(v).unwrap() == "\u{feff}旧文稿\r\n")
        );
    }

    #[test]
    fn diff_skips_shared_context_and_bounds_output() {
        assert_eq!(
            differences("x\n河\nz\n", "x\n岸\nz\n"),
            vec![(false, "河".into()), (true, "岸".into())]
        );
        assert!(differences("x", "x").is_empty());
        assert_eq!(differences("", &"x\n".repeat(500)).len(), MAX_ROWS);
    }
}
