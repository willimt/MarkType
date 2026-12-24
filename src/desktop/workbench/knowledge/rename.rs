//! Preview and commit are separate operations. A changed link set, a changed
//! document, an unsafe filename or a dirty affected tab invalidates the preview.

use super::*;
use crate::storage::LoadedDocument;
use std::collections::{BTreeMap, HashMap};
use std::fs;

mod commit;

#[cfg(test)]
mod tests;

const MAX_PLAN_BYTES: usize = 96 * 1024 * 1024;
const MAX_EDITS: usize = 50_000;

#[derive(Clone, PartialEq, Eq)]
struct Edit {
    range: Range<usize>,
    replacement: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub original: FileSnapshot,
    before: Arc<str>,
    after: Arc<str>,
    bom: bool,
    edits: Vec<Edit>,
}

impl Change {
    pub(super) fn count(&self) -> usize {
        self.edits.len()
    }

    pub(super) fn example(&self) -> Option<(&str, &str)> {
        let edit = self.edits.first()?;
        Some((&self.before[edit.range.clone()], &edit.replacement))
    }

    pub(super) fn all_examples(&self) -> Vec<(&str, &str)> {
        self.edits
            .iter()
            .take(50)
            .map(|edit| {
                (
                    self.before[edit.range.clone()].as_ref(),
                    edit.replacement.as_str(),
                )
            })
            .collect()
    }

    fn remap_cursor(&self, byte: usize) -> usize {
        let mut offset = byte;
        for edit in &self.edits {
            if byte <= edit.range.start {
                break;
            }
            offset -= (byte - edit.range.start).min(edit.range.len());
            offset += edit.replacement.len();
        }
        offset
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Plan {
    pub old: PathBuf,
    pub new: PathBuf,
    pub changes: Vec<Change>,
    root: PathBuf,
    canonical_root: PathBuf,
    en: bool,
}

impl Plan {
    pub(super) fn count(&self) -> usize {
        self.changes.iter().map(Change::count).sum()
    }

    fn source(&self) -> &Change {
        &self.changes[0]
    }

    fn check_file(&self, path: &Path) -> Result<(), String> {
        // Reject junctions and directory aliases before reading or writing a
        // document through a path that could lead outside this workspace.
        let rel = path.strip_prefix(&self.root).map_err(|e| e.to_string())?;
        let real = fs::canonicalize(path).map_err(|e| e.to_string())?;
        if links::key(&real) != links::key(&self.canonical_root.join(rel))
            || !real.starts_with(&self.canonical_root)
            || path.is_symlink()
        {
            return Err(label(
                self.en,
                format!("Unsafe path: {}", display_path(path)),
                format!("路径指向工作区外或经过链接，已停止：{}", display_path(path)),
            ));
        }
        Ok(())
    }
}

fn valid_segment(segment: &str) -> bool {
    let base = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        base.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        base.strip_prefix(prefix).is_some_and(|n| {
            n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || matches!(n, "¹" | "²" | "³")
        })
    });
    !reserved
        && !segment.is_empty()
        && segment.trim() == segment
        && !segment.starts_with('.')
        && !segment.ends_with('.')
        && !segment.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
        && !segment.contains(char::is_control)
}

#[cfg_attr(not(test), allow(dead_code))]
fn destination(old: &Path, name: &str, en: bool) -> Result<PathBuf, String> {
    let invalid = || {
        label(
            en,
            "Enter a valid filename without a folder path.",
            "请输入有效的文件名，不要包含目录路径。",
        )
        .to_owned()
    };
    if !valid_segment(name) {
        return Err(invalid());
    }
    let mut new = old.with_file_name(name);
    if !links::markdown(&new) {
        new = new.with_added_extension(old.extension().ok_or_else(invalid)?);
    }
    if new
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .encode_utf16()
        .count()
        > 255
    {
        return Err(invalid());
    }
    if links::key(&new) == links::key(old)
        || fs::symlink_metadata(&new).is_ok()
        || new.try_exists().map_err(|e| e.to_string())?
    {
        return Err(label(
            en,
            "Choose a different filename. The destination is already in use.",
            "目标名称已被占用，请换一个文件名。",
        )
        .to_owned());
    }
    Ok(new)
}

fn destination_in_root(old: &Path, root: &Path, name: &str, en: bool) -> Result<PathBuf, String> {
    let normalized = name.trim().replace('\\', "/");
    if !normalized.contains('/') {
        return destination(old, name, en);
    }
    let invalid = || {
        label(
            en,
            "Enter a valid workspace-relative path (no .., leading slash, or reserved names).",
            "请输入有效的相对路径（不要包含 ..、前导斜杠或系统保留名称）。",
        )
        .to_owned()
    };
    if normalized.starts_with('/') || normalized.ends_with('/') {
        return Err(invalid());
    }
    let mut rel = PathBuf::new();
    for part in normalized.split('/') {
        if !valid_segment(part) {
            return Err(invalid());
        }
        rel.push(part);
    }
    let mut new = root.join(rel);
    if !links::markdown(&new) {
        new = new.with_added_extension(old.extension().ok_or_else(invalid)?);
    }
    if new
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .encode_utf16()
        .count()
        > 255
    {
        return Err(invalid());
    }
    // Check every existing ancestor between root and target parent is a real dir (no symlink/file)
    let rel_from_root = new.strip_prefix(root).map_err(|_| invalid())?;
    let mut cur = root.to_path_buf();
    if let Some(parent_rel) = rel_from_root.parent() {
        for comp in parent_rel.components() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_dir() {
                        return Err(invalid());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    if links::key(&new) == links::key(old)
        || fs::symlink_metadata(&new).is_ok()
        || new.try_exists().map_err(|e| e.to_string())?
    {
        return Err(label(
            en,
            "Choose a different path. The destination is already in use.",
            "目标路径已被占用，请换一个名称。",
        )
        .to_owned());
    }
    Ok(new)
}

fn edits_for(
    text: &str,
    from: &Path,
    plan: &Plan,
    before: &links::Catalog,
    after: &links::Catalog,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<Edit>, String> {
    let old = links::key(&plan.old);
    let mut edits = BTreeMap::new();
    let from_after = if links::key(from) == old {
        &plan.new
    } else {
        from
    };
    let moving_dir = links::key(from) == old
        && plan.old.parent().map(links::key) != plan.new.parent().map(links::key);
    let ambiguous = || {
        label(
            plan.en,
            format!(
                "Cannot safely update a link in {}. Check ambiguous names or escapes.",
                display_path(from)
            ),
            format!(
                "无法安全更新“{}”中的链接，请检查同名文件或转义字符。",
                display_path(from)
            ),
        )
    };
    links::visit_links(text, |link| {
        if cancelled() {
            return Err(String::new());
        }
        if link.url.starts_with(['#', '?']) {
            return Ok(());
        }
        let Some(dest) = before.resolve(Some(from), link.url, link.wiki) else {
            return Ok(());
        };
        if links::key(dest) != old {
            // A new basename can shadow an unrelated Wiki shortcut, or moving a file
            // across directories can change its own relative outgoing links.
            if after
                .resolve(Some(from_after), link.url, link.wiki)
                .map(links::key)
                != Some(links::key(dest))
            {
                if moving_dir {
                    let replacement = links::replacement(&link, from_after, dest, dest, after)
                        .ok_or_else(ambiguous)?;
                    let range = link.path.ok_or_else(ambiguous)?;
                    if range.is_empty() {
                        return Err(ambiguous());
                    }
                    let start = range.start;
                    let edit = Edit { range, replacement };
                    if let Some(previous) = edits.get(&start)
                        && previous != &edit
                    {
                        return Err(ambiguous());
                    }
                    edits.insert(start, edit);
                    return Ok(());
                }
                return Err(ambiguous());
            }
            return Ok(());
        }
        let replacement = links::replacement(&link, from_after, &plan.old, &plan.new, after)
            .ok_or_else(ambiguous)?;
        let range = link.path.ok_or_else(ambiguous)?;
        if range.is_empty() {
            return Err(ambiguous());
        }
        // Multiple uses of a Markdown reference all share one definition.
        let start = range.start;
        let edit = Edit { range, replacement };
        if let Some(previous) = edits.get(&start)
            && previous != &edit
        {
            return Err(ambiguous());
        }
        edits.insert(start, edit);
        if edits.len() > MAX_EDITS {
            return Err(label(
                plan.en,
                "Too many links for a safe rename.",
                "链接过多，无法安全重命名。",
            )
            .into());
        }
        Ok(())
    })?;
    Ok(edits.into_values().collect())
}

fn changed_text(source: &str, edits: &[Edit], en: bool) -> Result<String, String> {
    let mut at = 0;
    let mut text = String::with_capacity(source.len());
    for edit in edits {
        let untouched = source.get(at..edit.range.start).ok_or_else(|| {
            label(
                en,
                "Overlapping link destinations.",
                "链接目标范围重叠，已停止。",
            )
            .to_owned()
        })?;
        text.push_str(untouched);
        text.push_str(&edit.replacement);
        if text.len() > crate::storage::MAX_DOC_BYTES as usize {
            return Err(label(
                en,
                "The updated document is too large.",
                "更新后的文稿过大。",
            )
            .to_owned());
        }
        at = edit.range.end;
    }
    text.push_str(&source[at..]);
    Ok(text)
}

fn changed_open_file(en: bool, path: &Path) -> String {
    label(
        en,
        format!(
            "Save or reload {} first, then preview again.",
            display_path(path)
        ),
        format!("请先保存或重新加载“{}”，再重新预览。", display_path(path)),
    )
}

pub(super) fn preview(
    ws: &Workspace,
    query: &str,
    cancelled: &impl Fn() -> bool,
) -> Result<Plan, String> {
    let root = ws.root.as_deref().expect("rename requires a workspace");
    let source = ws
        .current()
        .path
        .as_deref()
        .expect("rename requires a saved file");
    let old_key = links::key(source);
    let new = destination_in_root(source, root, query, ws.en)?;
    if ws
        .open
        .iter()
        .filter_map(|o| o.path.as_ref())
        .any(|p| links::key(p) == links::key(&new))
    {
        return Err(changed_open_file(ws.en, &new));
    }
    let scan = ws.scan(cancelled);
    if scan.unreadable > 0 {
        return Err(label(
            ws.en,
            "Some workspace entries cannot be read. No files changed.",
            "工作区存在无法读取的条目，未更改任何文件。",
        )
        .to_owned());
    }
    let old = scan
        .entries
        .iter()
        .find(|e| !e.is_dir && links::key(&e.path) == old_key)
        .map(|e| e.path.clone())
        .ok_or_else(|| changed_open_file(ws.en, source))?;
    let rel_new = new
        .strip_prefix(root)
        .map_or_else(|_| new.clone(), |rel| root.join(rel));
    let new = if rel_new.parent().map(links::key) == old.parent().map(links::key) {
        old.with_file_name(rel_new.file_name().expect("checked filename"))
    } else {
        rel_new
    };
    let mut plan = Plan {
        old,
        new,
        changes: vec![],
        root: root.to_owned(),
        en: ws.en,
        canonical_root: fs::canonicalize(root).map_err(|e| e.to_string())?,
    };
    let before = links::Catalog::new(Some(root), &scan.entries);
    let mut entries = scan.entries;
    for entry in &mut entries {
        if entry.path == plan.old {
            entry.path = plan.new.clone();
        }
    }
    let after = links::Catalog::new(Some(root), &entries);
    let mut opened = HashMap::new();
    for tab in &ws.open {
        if let Some(path) = &tab.path
            && opened.insert(links::key(path), tab).is_some()
        {
            return Err(changed_open_file(ws.en, path));
        }
        // A draft can already point at this document, even if it has never
        // been saved, or its backing file was deleted since it was opened.
        if tab.blocked
            && let Some(text) = &tab.buffer
        {
            if let Some(path) = tab.path.as_deref() {
                if links::key(path).starts_with(links::key(root))
                    && !edits_for(text, path, &plan, &before, &after, cancelled)?.is_empty()
                {
                    return Err(changed_open_file(ws.en, path));
                }
            } else {
                links::visit_links(text, |link| {
                    if before
                        .resolve(None, link.url, link.wiki)
                        .map(links::key)
                        .as_ref()
                        == Some(&old_key)
                    {
                        return Err(label(
                            ws.en,
                            format!("Save the draft “{}” before updating its links.", tab.title),
                            format!("草稿“{}”引用了当前文稿，请先保存该草稿。", tab.title),
                        ));
                    }
                    Ok(())
                })?;
            }
        }
    }
    let mut bytes = 0;
    let mut edits_count = 0;
    for entry in entries {
        if cancelled() {
            return Err(String::new());
        }
        if entry.is_dir || !links::markdown(&entry.path) {
            continue;
        }
        let rename = entry.path == plan.new;
        let path = if rename { &plan.old } else { &entry.path };
        plan.check_file(path)?;
        let LoadedDocument { text, snapshot } =
            read_markdown_file(path).map_err(|e| e.to_string())?;
        let edits = edits_for(&text, path, &plan, &before, &after, cancelled)?;
        let tab = opened.get(&links::key(path));
        if !rename && edits.is_empty() {
            continue;
        }
        if tab.is_some_and(|tab| tab.blocked || tab.sha.as_ref() != Some(&snapshot.sha256_hex))
            || fs::metadata(path)
                .map_err(|e| e.to_string())?
                .permissions()
                .readonly()
        {
            return Err(changed_open_file(ws.en, path));
        }
        let bom = snapshot.byte_len != text.len() as u64;
        let updated = changed_text(&text, &edits, ws.en)?;
        bytes += updated.len() + text.len();
        edits_count += edits.len();
        if bytes > MAX_PLAN_BYTES
            || edits_count > MAX_EDITS
            || updated.len() + usize::from(bom) * 3 > crate::storage::MAX_DOC_BYTES as usize
        {
            return Err(label(
                ws.en,
                "Too much text for one safe rename. No files changed.",
                "本次涉及的内容过多，无法安全重命名，未更改任何文件。",
            )
            .to_owned());
        }
        plan.changes.push(Change {
            original: snapshot,
            before: text.into(),
            after: updated.into(),
            edits,
            bom,
        });
    }
    // Destination first. Remaining writes have a deterministic order, even if
    // the OS returned a different directory enumeration during verification.
    plan.changes
        .sort_by_key(|c| (c.original.path != plan.old, c.original.path.clone()));
    if plan
        .changes
        .first()
        .is_none_or(|c| c.original.path != plan.old)
    {
        return Err(changed_open_file(ws.en, source));
    }
    Ok(plan)
}

impl Workbench {
    pub(super) fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.knowledge.panel else {
            return;
        };
        if self.preview || panel.committing || self.overlay != OverlayKind::Knowledge {
            return;
        }
        let Some(Ok(Output::Rename(plan))) = panel.result.take() else {
            return;
        };
        let ws = panel.workspace.clone();
        let query = panel.input.read(cx).value().to_string();
        let unchanged = self.folder_root == ws.root
            && self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| t.id == ws.active)
            && self.tabs.iter().all(|tab| {
                let Some(path) = tab.path.as_deref() else {
                    return true;
                };
                if links::key(path) == links::key(&plan.new) {
                    return false;
                }
                if !plan
                    .changes
                    .iter()
                    .any(|c| links::key(&c.original.path) == links::key(path))
                {
                    return true;
                }
                let w = tab.writer.read(cx);
                !tab.is_dirty(cx)
                    && !tab.conflict
                    && !w.read_only
                    && w.prose.preedit().is_none()
                    && w.editor.marked_range().is_none()
                    && ws.open.iter().any(|o| {
                        o.id == tab.id
                            && o.path == tab.path
                            && o.revision == w.editor.document.revision()
                            && o.sha.as_ref() == tab.file.as_ref().map(|f| &f.sha256_hex)
                    })
            });
        if !unchanged {
            panel.result = Some(Err(changed_open_file(ws.en, &plan.old)));
            cx.notify();
            return;
        }
        panel.committing = true;
        window.focus(&self.wb_focus, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // Re-scan immediately before committing. This also catches
                    // references added to a formerly unrelated file since preview.
                    let verified = preview(&ws, &query, &|| false)?;
                    if verified != plan {
                        return Err(label(
                            ws.en,
                            "The workspace changed. Refresh the preview before renaming.",
                            "工作区内容已变动，请刷新预览后再重命名。",
                        )
                        .to_owned());
                    }
                    drop(verified);
                    let saved = plan.commit()?;
                    Ok((plan, saved))
                })
                .await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |wb, cx| {
                    if let Some(panel) = &mut wb.knowledge.panel {
                        panel.committing = false;
                    }
                    match result {
                        Ok((plan, saved)) => {
                            wb.sync_renamed_documents(&plan, saved, cx);
                            wb.close_knowledge(window, cx);
                        }
                        Err(error) => {
                            if let Some(panel) = &mut wb.knowledge.panel {
                                panel.result = Some(Err(error));
                                Self::focus_input(&panel.input, window, cx);
                            } else {
                                wb.show_toast(FeedbackTone::Error, error, cx);
                            }
                            wb.refresh_folder(cx);
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn sync_renamed_documents(
        &mut self,
        plan: &Plan,
        snapshots: Vec<FileSnapshot>,
        cx: &mut Context<Self>,
    ) {
        let mut conflict = false;
        for (change, saved) in plan.changes.iter().zip(snapshots) {
            let Some(tab) = self.tabs.iter_mut().find(|tab| {
                tab.path
                    .as_ref()
                    .is_some_and(|p| links::key(p) == links::key(&change.original.path))
            }) else {
                continue;
            };
            let unchanged = tab.writer.update(cx, |w, cx| {
                w.base_dir = saved.path.parent().map(Path::to_owned);
                if w.markdown_source() != change.before.as_ref()
                    || w.prose.preedit().is_some()
                    || w.editor.marked_range().is_some()
                {
                    // A late edit must remain in memory. Mark a conflict rather
                    // than undoing it or claiming that it was written to disk.
                    return false;
                }
                if change.before != change.after {
                    let cursor = if w.uses_prose_canvas() {
                        w.prose.selection().head()
                    } else {
                        change.remap_cursor(w.editor.document.selection().head)
                    };
                    let scroll = w.scroll_offset_y();
                    w.replace_document_markdown_cx(&change.after, cx);
                    w.restore_viewport_cx(cursor, scroll.to_bits(), cx);
                }
                true
            });
            tab.title = saved
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            tab.path = Some(saved.path.clone());
            tab.file = Some(saved);
            tab.saved = SavedText::new(change.after.to_string());
            tab.conflict = !unchanged;
            conflict |= !unchanged;
        }
        self.knowledge.history.renamed(&plan.old, &plan.new);
        self.rename_closed_paths(&plan.old, &plan.new);
        self.move_revision_history(&plan.old, &plan.new, cx);
        let old_key = links::key(&plan.old);
        for ws in &mut self.prefs.recent_workspaces {
            for path in ws.open_tabs.iter_mut().chain(&mut ws.active_file) {
                if links::key(path) == old_key {
                    *path = plan.new.clone();
                }
            }
        }
        self.prefs
            .rename_workspace_pinned_file(&plan.old, &plan.new);
        self.recent_paths
            .retain(|p| links::key(p) != old_key && links::key(p) != links::key(&plan.new));
        self.insert_recent(&plan.new, cx);
        self.snapshot_current_workspace_tabs();
        self.persist_prefs();
        self.refresh_folder(cx);
        if self.find.open {
            self.refresh_find_matches(cx);
        }
        self.dirty_since = Some(Instant::now());
        self.enqueue_checkpoint(cx);
        if conflict {
            self.show_toast(
                FeedbackTone::Warning,
                label(
                    plan.en,
                    "Renamed. A newer edit was kept in memory. Review it before saving.",
                    "已重命名。已保留编辑器中的最新改动，请核对后再保存。",
                ),
                cx,
            );
        } else {
            let count = plan.count();
            self.show_toast(
                FeedbackTone::Success,
                label(
                    plan.en,
                    format!("File renamed. Updated {count} link destinations."),
                    format!("已重命名，更新了 {count} 处链接。"),
                ),
                cx,
            );
        }
    }
}
