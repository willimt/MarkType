//! Workspace folder mounting, Zed-style workspace switcher, and per-workspace tab memory.

use super::*;
use crate::preferences::workspace_path_key;
use crate::session::MAX_RECENT_PATHS;
use std::collections::HashMap;

/// Untitled editors have no path. Their IDs are valid only in this window
/// and never go into the preferences shared by other windows.
pub(super) struct DraftLayout {
    root: PathBuf,
    /// Number of named tabs to the left, followed by the editor's tab ID.
    slots: Vec<(usize, usize)>,
    active: Option<usize>,
}

/// Prefer the workspace's saved selection, then its first available document.
/// Use tab IDs since reapplying the workspace order changes indices.
fn workspace_selection(
    restored: &[(PathBuf, Option<usize>)],
    saved: Option<&Path>,
    retained: Option<usize>,
) -> Option<usize> {
    let mut first = None;
    for (path, id) in restored {
        let Some(id) = *id else { continue };
        if saved.is_some_and(|active| same_workspace_path(path, active)) {
            return Some(id);
        }
        first.get_or_insert(id);
    }
    first.or(retained)
}

/// Keep unrelated drafts in their original order ahead of the workspace's
/// tabs. A retained editor that belongs to this workspace goes back in place.
fn order_workspace_tabs<T>(
    unpinned: &mut [T],
    files: impl Iterator<Item = Option<usize>>,
    drafts: &[(usize, usize)],
    id: impl Fn(&T) -> usize,
) {
    let mut positions = HashMap::new();
    for (pos, tab) in files.enumerate() {
        if let Some(tab) = tab {
            positions.entry(tab).or_insert((pos, usize::MAX));
        }
    }
    for (i, &(before, tab)) in drafts.iter().enumerate() {
        positions.entry(tab).or_insert((before, i));
    }
    unpinned.sort_by_key(|t| positions.get(&id(t)).copied());
}

fn file_key(path: &Path) -> PathBuf {
    match std::fs::canonicalize(path) {
        Ok(resolved) => workspace_path_key(&resolved),
        Err(_) => workspace_path_key(path),
    }
}

/// Each restored file is already unique by resolved path. Preserve the
/// previous newest-first order, pruning aliases from the older entries.
fn merge_recent_files(
    opened: Vec<PathBuf>,
    opened_keys: &HashSet<PathBuf>,
    previous: &[PathBuf],
) -> Vec<PathBuf> {
    opened
        .into_iter()
        .rev()
        .chain(
            previous
                .iter()
                .filter(|p| !opened_keys.contains(&file_key(p)))
                .cloned(),
        )
        .take(MAX_RECENT_PATHS)
        .collect()
}

impl Workbench {
    pub(super) fn refresh_folder(&mut self, cx: &mut Context<Self>) {
        self.knowledge.invalidate_dock();
        let Some(root) = self.folder_root.clone() else {
            return;
        };
        // Only the current scan has a strong handle. A subsequent refresh,
        // workspace switch or closed window cancels the worker and its result.
        let ticket = std::sync::Arc::new(());
        let current = std::sync::Arc::downgrade(&ticket);
        self.folder_scan = Some(ticket);
        cx.spawn(async move |this, cx| {
            let worker = current.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::storage::scan_workspace(&root, || worker.strong_count() == 0)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if current.strong_count() == 0 {
                    return;
                }
                wb.folder_scan = None;
                wb.folder_entries = result.entries;
                wb.sync_wiki_targets_to_tabs(cx);
                if result.unreadable > 0 {
                    let count = result.unreadable;
                    let msg = if wb.prefs.language.is_english() {
                        format!("Skipped {count} unreadable workspace entries. Refresh to retry.")
                    } else {
                        format!("工作区有 {count} 个条目无法读取，请刷新重试。")
                    };
                    wb.show_toast(FeedbackTone::Warning, msg, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_workspace_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let dir = normalize_workspace_path(&dir);
        let changed = self
            .folder_root
            .as_deref()
            .is_none_or(|cur| !same_workspace_path(cur, &dir));
        if changed {
            self.pending_open = None;
            self.collapsed_folders.clear();
            self.folder_entries.clear();
            self.folder_visible = FOLDER_PAGE;
        }
        self.folder_root = Some(dir.clone());
        self.refresh_folder(cx);
        self.sidebar_open = true;
        if self.prefs.record_workspace(&dir) && !self.preview {
            self.persist_prefs();
        }
        self.dirty_since = Some(Instant::now());
    }

    pub(super) fn toggle_collapsed_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let normalized = normalize_workspace_path(&dir);
        let existing = self
            .collapsed_folders
            .iter()
            .find(|p| same_workspace_path(p, &normalized))
            .cloned();
        if let Some(prev) = existing {
            self.collapsed_folders.remove(&prev);
        } else {
            self.collapsed_folders.insert(normalized);
        }
        cx.notify();
    }

    pub(super) fn snapshot_current_workspace_tabs(&mut self) -> bool {
        let Some(root) = self.folder_root.clone() else {
            return false;
        };
        let mut open_tabs = Vec::with_capacity(self.tabs.len());
        let mut slots = Vec::new();
        for tab in &self.tabs {
            if let Some(path) = &tab.path {
                open_tabs.push(path.clone());
            } else {
                slots.push((open_tabs.len(), tab.id));
            }
        }
        let active = self.tabs.get(self.active_tab);
        let active_file = active.and_then(|t| t.path.clone());
        let changed = self
            .prefs
            .save_workspace_tabs(&root, open_tabs, active_file);
        self.workspace_drafts.retain(|layout| {
            !same_workspace_path(&layout.root, &root)
                && self.prefs.workspace_session(&layout.root).is_some()
        });
        if !slots.is_empty() {
            self.workspace_drafts.push(DraftLayout {
                root,
                slots,
                active: active.filter(|t| t.path.is_none()).map(|t| t.id),
            });
        }
        changed
    }

    pub(super) fn workspace_display_name(path: &Path) -> String {
        path.file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| display_path(path))
    }

    pub(super) fn default_workspace_switcher_selection(&self) -> usize {
        if self.prefs.recent_workspaces.len() >= 2
            && self
                .folder_root
                .as_deref()
                .is_some_and(|cur| same_workspace_path(cur, &self.prefs.recent_workspaces[0].path))
        {
            1
        } else {
            0
        }
    }

    pub(super) fn open_workspace_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot_current_workspace_tabs() && !self.preview {
            self.persist_prefs();
        }
        self.overlay = OverlayKind::WorkspaceSwitcher;
        self.ws_switcher_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.ws_switcher_selected = self.default_workspace_switcher_selection();
        self.ws_switcher_scroll
            .scroll_to_item(self.ws_switcher_selected);
        Self::focus_input(&self.ws_switcher_input, window, cx);
        cx.notify();
    }

    pub(super) fn switch_to_workspace(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_open = None;
        let target = normalize_workspace_path(&dir);
        if !target.is_dir() {
            let msg = tr_name(
                self.prefs.language,
                "workspace.missing_toast",
                &display_path(&target),
            );
            self.show_toast(FeedbackTone::Warning, msg, cx);
            cx.notify();
            return;
        }

        if self
            .folder_root
            .as_deref()
            .is_some_and(|cur| same_workspace_path(cur, &target))
        {
            self.refresh_folder(cx);
            self.sidebar_open = true;
            self.overlay = OverlayKind::None;
            self.focus_tab(self.active_tab, window, cx);
            cx.notify();
            return;
        }

        self.snapshot_current_workspace_tabs();
        let (saved_tabs, saved_active) = self
            .prefs
            .workspace_session(&target)
            .map(|s| (s.open_tabs.clone(), s.active_file.clone()))
            .unwrap_or_default();

        // Keep any unsaved drafts intact so switching workspaces never loses edits.
        let active_id = self.tabs.get(self.active_tab).map(|tab| tab.id);
        for i in (0..self.tabs.len()).rev() {
            if !self.is_pinned(i) && !self.tabs[i].is_dirty(cx) {
                self.remember_closed_tab(i, cx);
                self.tabs.remove(i);
            }
        }
        let kept_dirty = self.tabs.iter().filter(|tab| tab.is_dirty(cx)).count();
        // Give the saved selection priority at capacity without changing its
        // display position. Some paths may already be open or no longer exist.
        let mut pending: Vec<_> = saved_tabs.into_iter().enumerate().collect();
        if pending.len() + self.tabs.len() > MAX_OPEN_TABS
            && let Some(active) = saved_active.as_deref()
        {
            pending.sort_by_key(|(_, p)| !same_workspace_path(p, active));
        }

        self.folder_root = Some(target.clone());
        self.collapsed_folders.clear();
        self.folder_entries.clear();
        self.folder_visible = FOLDER_PAGE;
        self.refresh_folder(cx);
        self.sidebar_open = true;

        let mut restored = vec![None; pending.len()];
        let mut reached_limit = false;
        // Resolve each path once instead of hitting the filesystem for every
        // pair of open and saved tabs. Two edited copies may share a path.
        let mut by_file = HashMap::new();
        for tab in &self.tabs {
            if let Some(path) = &tab.path {
                by_file.entry(file_key(path)).or_insert(tab.id);
            }
        }
        let mut opened = Vec::new();
        let mut opened_keys = HashSet::new();
        for (rank, p) in pending {
            let key = file_key(&p);
            if let Some(&id) = by_file.get(&key) {
                restored[rank] = Some((p, Some(id)));
                continue;
            }
            if !p.is_file() {
                continue;
            }
            if self.tabs.len() >= MAX_OPEN_TABS {
                reached_limit = true;
                restored[rank] = Some((p, None));
                continue;
            }
            if let Ok(loaded) = read_markdown_file(&p) {
                let title = Self::workspace_display_name(&p);
                self.push_tab_with_content(
                    NewTabArgs {
                        title,
                        path: Some(p.clone()),
                        file: Some(loaded.snapshot),
                        saved_sha256: None,
                        force_crlf: false,
                        content: loaded.text,
                        mode: ViewMode::LivePreview,
                        recovered: false,
                    },
                    window,
                    cx,
                );
                let id = self.tabs[self.active_tab].id;
                by_file.insert(key.clone(), id);
                opened_keys.insert(key);
                opened.push(p.clone());
                restored[rank] = Some((p, Some(id)));
            }
        }
        if !opened.is_empty() {
            self.recent_paths = merge_recent_files(opened, &opened_keys, &self.recent_paths);
            if !self.preview {
                crate::desktop::sync_windows_jumplist(&self.recent_paths, cx);
            }
        }

        if self.tabs.is_empty() {
            self.push_tab_with_content(
                NewTabArgs {
                    title: tr(self.prefs.language, "app.untitled"),
                    path: None,
                    file: None,
                    saved_sha256: None,
                    force_crlf: false,
                    content: String::new(),
                    mode: ViewMode::LivePreview,
                    recovered: false,
                },
                window,
                cx,
            );
        }

        let layout = self
            .workspace_drafts
            .iter()
            .find(|d| same_workspace_path(&d.root, &target));
        let active_draft = layout
            .and_then(|d| d.active)
            .filter(|id| self.tab_index(*id).is_some());
        let pinned = self.tools.pinned.len();
        order_workspace_tabs(
            &mut self.tabs[pinned..],
            restored
                .iter()
                .map(|item| item.as_ref().and_then(|(_, id)| *id)),
            layout.map_or(&[], |d| d.slots.as_slice()),
            |tab| tab.id,
        );
        let restored: Vec<_> = restored.into_iter().flatten().collect();
        let selected = active_draft
            .or_else(|| workspace_selection(&restored, saved_active.as_deref(), active_id));
        self.active_tab = selected
            .and_then(|id| self.tab_index(id))
            .unwrap_or_default();
        self.on_active_tab_changed(cx);
        self.tab_scroll.scroll_to_item(self.active_tab);

        let active_after = restored.iter().find_map(|(path, id)| {
            (*id == Some(self.tabs[self.active_tab].id)).then(|| path.clone())
        });
        let restored_existing = restored.into_iter().map(|(path, _)| path).collect();
        self.prefs
            .save_workspace_tabs(&target, restored_existing, active_after);
        if !self.preview {
            self.persist_prefs();
        }

        self.overlay = OverlayKind::None;
        self.dirty_since = Some(Instant::now());
        self.focus_tab(self.active_tab, window, cx);

        let ws_name = Self::workspace_display_name(&target);
        let msg = if kept_dirty > 0 {
            rust_i18n::t!(
                "workspace.switched_kept_dirty",
                locale = self.prefs.language.locale_code(),
                name = ws_name,
                count = kept_dirty
            )
            .to_string()
        } else {
            tr_name(self.prefs.language, "workspace.switched_toast", &ws_name)
        };
        if reached_limit {
            let message = if self.prefs.language.is_english() {
                format!("{msg} Some tabs could not be opened at the {MAX_OPEN_TABS}-tab limit.")
            } else {
                format!("{msg} 已达到 {MAX_OPEN_TABS} 个标签页上限，部分文件未打开。")
            };
            self.show_toast(FeedbackTone::Warning, message, cx);
        } else {
            self.show_toast(FeedbackTone::Info, msg, cx);
        }
        cx.notify();
    }

    pub(super) fn close_current_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_open = None;
        if self.snapshot_current_workspace_tabs() && !self.preview {
            self.persist_prefs();
        }
        self.folder_root = None;
        self.knowledge.invalidate_dock();
        self.folder_scan = None;
        self.folder_entries.clear();
        self.sync_wiki_targets_to_tabs(cx);
        self.collapsed_folders.clear();
        self.overlay = OverlayKind::None;
        self.dirty_since = Some(Instant::now());
        self.focus_tab(self.active_tab, window, cx);
        self.show_toast(
            FeedbackTone::Info,
            tr(self.prefs.language, "workspace.closed_toast"),
            cx,
        );
        cx.notify();
    }

    pub(super) fn build_workspace_switcher_rows(
        &self,
        cx: &Context<Self>,
    ) -> Vec<(WorkspaceSession, bool, usize)> {
        let query = self.ws_switcher_input.read(cx).value().to_string();
        let trimmed = query.trim();

        let mut candidates: Vec<WorkspaceSession> = self.prefs.recent_workspaces.clone();
        if let Some(cur) = self.folder_root.as_deref()
            && !candidates
                .iter()
                .any(|ws| same_workspace_path(&ws.path, cur))
        {
            candidates.insert(
                0,
                WorkspaceSession {
                    path: normalize_workspace_path(cur),
                    open_tabs: Vec::new(),
                    active_file: None,
                    pinned_files: Vec::new(),
                },
            );
        }

        let live_tab_count = self.tabs.iter().filter(|t| t.path.is_some()).count();
        let mut scored: Vec<(u32, usize, WorkspaceSession, bool, usize)> = Vec::new();
        for (idx, ws) in candidates.into_iter().enumerate() {
            let is_current = self
                .folder_root
                .as_deref()
                .is_some_and(|cur| same_workspace_path(cur, &ws.path));
            let name = Self::workspace_display_name(&ws.path);
            let path_disp = display_path(&ws.path);
            if let Some(score) = match_workspace_query(&name, &path_disp, &query) {
                let tab_count = if is_current {
                    live_tab_count
                } else {
                    ws.open_tabs.len()
                };
                scored.push((score, idx, ws, is_current, tab_count));
            }
        }
        if !trimmed.is_empty() {
            scored.sort_by_key(|(score, idx, _, _, _)| (*score, *idx));
        }
        scored
            .into_iter()
            .map(|(_, _, ws, cur, count)| (ws, cur, count))
            .collect()
    }

    pub(super) fn create_new_file_in_dir(
        &mut self,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut seq = 1usize;
        let path = loop {
            let candidate = dir.join(format!("note-{seq}.md"));
            if !candidate.exists() {
                break candidate;
            }
            seq += 1;
        };
        let initial = tr(self.prefs.language, "sidebar.new_note_heading");
        if let Err(err) = crate::storage::save_as_new_file(&path, &initial, false) {
            self.show_toast(FeedbackTone::Error, err.to_string(), cx);
            return;
        }
        let normalized_dir = normalize_workspace_path(dir);
        self.collapsed_folders
            .retain(|p| !same_workspace_path(p, &normalized_dir));
        self.refresh_folder(cx);
        let _ = self.open_file_sync(&path, false, window, cx);
        cx.notify();
    }

    fn toggle_sidebar_pin_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(root) = self.folder_root.clone() else {
            return;
        };
        let pinned = self.prefs.toggle_workspace_pinned_file(&root, path);
        if !self.preview {
            self.persist_prefs();
        }
        self.dirty_since = Some(Instant::now());
        let en = self.prefs.language.is_english();
        let msg = if pinned {
            if en {
                "Pinned to top of Documents"
            } else {
                "已置顶到文档顶部"
            }
        } else if en {
            "Unpinned from Documents"
        } else {
            "已取消置顶"
        };
        self.show_toast(FeedbackTone::Info, msg, cx);
        cx.notify();
    }

    fn open_file_in_right_split(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_active_id = self.tabs.get(self.active_tab).map(|t| t.id);
        let already_open_idx = self.tabs.iter().position(|t| {
            t.path
                .as_deref()
                .is_some_and(|p| same_workspace_path(p, path))
        });
        let target_idx = match already_open_idx {
            Some(idx) => idx,
            None => {
                if let Err(err) = self.open_file_in_batch(path, false, true, window, cx) {
                    self.show_toast(FeedbackTone::Warning, err, cx);
                    return;
                }
                match self.tabs.iter().position(|t| {
                    t.path
                        .as_deref()
                        .is_some_and(|p| same_workspace_path(p, path))
                }) {
                    Some(idx) => idx,
                    None => return,
                }
            }
        };
        if self.tabs.len() < 2 {
            let msg = self.tool_text(
                "请先打开另一篇文稿再分栏对照",
                "Open another document first to split",
            );
            self.show_toast(FeedbackTone::Info, msg, cx);
            return;
        }
        let target_id = self.tabs[target_idx].id;
        if let Some(prev_id) = prev_active_id
            && prev_id != target_id
            && let Some(prev_idx) = self.tab_index(prev_id)
        {
            self.active_tab = prev_idx;
            self.on_active_tab_changed(cx);
        }
        if let Some(ref_idx) = self.tab_index(target_id) {
            self.set_reference(ref_idx, window, cx);
        }
    }

    fn duplicate_workspace_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let en = self.prefs.language.is_english();
        let copy_path = next_duplicate_path(path, en);
        let is_md = is_markdown_file_path(path);
        let open_live = self
            .tabs
            .iter()
            .find(|t| {
                t.path
                    .as_deref()
                    .is_some_and(|p| same_workspace_path(p, path))
            })
            .map(|t| {
                let w = t.writer.read(cx);
                (w.markdown_source().to_owned(), w.is_crlf())
            });
        let result: Result<(), String> = if is_md {
            let content_and_crlf = match open_live {
                Some(pair) => Ok(pair),
                None => read_markdown_file(path)
                    .map(|loaded| {
                        let crlf = loaded.text.contains("\r\n");
                        (loaded.text, crlf)
                    })
                    .map_err(|e| e.to_string()),
            };
            content_and_crlf.and_then(|(text, crlf)| {
                crate::storage::save_as_new_file(&copy_path, &text, crlf)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            })
        } else {
            use std::io::Write;
            std::fs::read(path)
                .and_then(|bytes| {
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&copy_path)?;
                    file.write_all(&bytes)
                })
                .map_err(|e| e.to_string())
        };
        if let Err(err) = result {
            self.show_toast(FeedbackTone::Error, err, cx);
            return;
        }
        self.refresh_folder(cx);
        if is_md {
            let _ = self.open_file_sync(&copy_path, false, window, cx);
        }
        let name = Self::workspace_display_name(&copy_path);
        let msg = if en {
            format!("Created copy \"{name}\"")
        } else {
            format!("已创建副本“{name}”")
        };
        self.show_toast(FeedbackTone::Success, msg, cx);
        cx.notify();
    }

    pub(super) fn confirm_delete_workspace_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = std::fs::remove_file(path) {
            self.show_toast(FeedbackTone::Error, err.to_string(), cx);
            return;
        }
        let matching_ids: Vec<usize> = self
            .tabs
            .iter()
            .filter(|t| {
                t.path
                    .as_deref()
                    .is_some_and(|p| same_workspace_path(p, path))
            })
            .map(|t| t.id)
            .collect();
        for id in matching_ids {
            if let Some(idx) = self.tab_index(id) {
                self.force_close_tab(idx, window, cx);
            }
        }
        self.remove_closed_path(path);
        self.remove_recent_path(path, cx);
        let unpinned = self.prefs.remove_workspace_pinned_file(path);
        if unpinned && !self.preview {
            self.persist_prefs();
        }
        self.refresh_folder(cx);
        let name = Self::workspace_display_name(path);
        let msg = if self.prefs.language.is_english() {
            format!("Deleted \"{name}\"")
        } else {
            format!("已删除“{name}”")
        };
        self.show_toast(FeedbackTone::Success, msg, cx);
        cx.notify();
    }

    pub(super) fn sidebar_context_menu(
        &self,
        path: &Path,
        is_dir: bool,
        from_recent: bool,
        pal: Palette,
        cx: &Context<Self>,
    ) -> UiMenu {
        let en = self.prefs.language.is_english();
        let target = path.to_path_buf();
        let action = |run: fn(&mut Self, &Path, &mut Window, &mut Context<Self>)| {
            let host = cx.entity();
            let path = target.clone();
            move |w: &mut Window, c: &mut App| {
                host.update(c, |wb, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.notify();
                    run(wb, &path, w, cx);
                });
            }
        };
        let reveal_label = if cfg!(target_os = "macos") {
            if en {
                "Reveal in Finder"
            } else {
                "在访达中显示"
            }
        } else if en {
            "Reveal in Explorer"
        } else {
            "在文件管理器中显示"
        };

        if from_recent {
            return UiMenu::new("sidebar-ctx-menu", pal, &self.popup_menu)
                .width(244.)
                .item(
                    UiMenuRow::new("sc-open", if en { "Open" } else { "打开" }, pal)
                        .icon_spacer()
                        .on_click(action(|wb, p, w, c| {
                            wb.open_selected_file(p.to_path_buf(), w, c);
                        })),
                )
                .item(
                    UiMenuRow::new(
                        "sc-split-right",
                        if en {
                            "Open in Right Split"
                        } else {
                            "在右侧分栏打开"
                        },
                        pal,
                    )
                    .editor_icon("panel-right")
                    .on_click(action(|wb, p, w, c| {
                        wb.open_file_in_right_split(p, w, c);
                    })),
                )
                .separator()
                .item(
                    UiMenuRow::new(
                        "sc-copy-path",
                        if en {
                            "Copy File Path"
                        } else {
                            "复制文件路径"
                        },
                        pal,
                    )
                    .editor_icon("copy")
                    .on_click(action(|wb, p, _, c| {
                        c.write_to_clipboard(ClipboardItem::new_string(display_path(p)));
                        let msg = wb.tool_text("已复制文件路径", "Copied file path");
                        wb.show_toast(FeedbackTone::Success, msg, c);
                    })),
                )
                .item(
                    UiMenuRow::new("sc-reveal", reveal_label, pal)
                        .editor_icon("folder")
                        .on_click(action(|_, p, _, c| {
                            c.reveal_path(&system_open_path(p));
                        })),
                )
                .separator()
                .item(
                    UiMenuRow::new(
                        "sc-rm-recent",
                        if en {
                            "Remove from Recent"
                        } else {
                            "从最近浏览移除"
                        },
                        pal,
                    )
                    .editor_icon("trash")
                    .danger(true)
                    .on_click(action(|wb, p, _, c| {
                        wb.remove_recent_path(p, c);
                    })),
                );
        }

        if is_dir {
            let is_collapsed = self
                .collapsed_folders
                .iter()
                .any(|p| same_workspace_path(p, path));
            let toggle_label = if is_collapsed {
                if en {
                    "Expand Folder"
                } else {
                    "展开文件夹"
                }
            } else if en {
                "Collapse Folder"
            } else {
                "折叠文件夹"
            };
            return UiMenu::new("sidebar-ctx-menu", pal, &self.popup_menu)
                .width(244.)
                .item(
                    UiMenuRow::new(
                        "sc-new-here",
                        if en {
                            "New Note Here"
                        } else {
                            "在此新建笔记"
                        },
                        pal,
                    )
                    .editor_icon("edit")
                    .on_click(action(|wb, p, w, c| {
                        wb.create_new_file_in_dir(p, w, c);
                    })),
                )
                .item(
                    UiMenuRow::new("sc-toggle-dir", toggle_label, pal)
                        .editor_icon("folder")
                        .on_click(action(|wb, p, _, c| {
                            wb.toggle_collapsed_folder(p.to_path_buf(), c);
                        })),
                )
                .separator()
                .item(
                    UiMenuRow::new(
                        "sc-copy-dir",
                        if en {
                            "Copy Folder Path"
                        } else {
                            "复制文件夹路径"
                        },
                        pal,
                    )
                    .editor_icon("copy")
                    .on_click(action(|wb, p, _, c| {
                        c.write_to_clipboard(ClipboardItem::new_string(display_path(p)));
                        let msg = wb.tool_text("已复制文件夹路径", "Copied folder path");
                        wb.show_toast(FeedbackTone::Success, msg, c);
                    })),
                )
                .item(
                    UiMenuRow::new("sc-reveal-dir", reveal_label, pal)
                        .editor_icon("folder")
                        .on_click(action(|_, p, _, c| {
                            c.reveal_path(&system_open_path(p));
                        })),
                );
        }

        let is_pinned = self.folder_root.as_deref().is_some_and(|root| {
            self.prefs
                .workspace_pinned_files(root)
                .iter()
                .any(|p| same_workspace_path(p, path))
        });
        let can_rename = is_markdown_file_path(path)
            && self
                .folder_root
                .as_deref()
                .is_some_and(|root| path.starts_with(root));

        let mut menu = UiMenu::new("sidebar-ctx-menu", pal, &self.popup_menu)
            .width(244.)
            .item(
                UiMenuRow::new(
                    "sc-pin",
                    if is_pinned {
                        if en { "Unpin" } else { "取消置顶" }
                    } else if en {
                        "Pin"
                    } else {
                        "置顶"
                    },
                    pal,
                )
                .editor_icon("pin")
                .active(is_pinned)
                .on_click(action(|wb, p, _, c| {
                    wb.toggle_sidebar_pin_file(p, c);
                })),
            )
            .item(
                UiMenuRow::new(
                    "sc-open-tab",
                    if en {
                        "Open in New Tab"
                    } else {
                        "在新标签页中打开"
                    },
                    pal,
                )
                .icon_spacer()
                .on_click(action(|wb, p, w, c| {
                    if let Err(err) = wb.open_file_in_batch(p, false, true, w, c) {
                        wb.show_toast(FeedbackTone::Warning, err, c);
                    }
                })),
            )
            .item(
                UiMenuRow::new(
                    "sc-split-right",
                    if en {
                        "Open in Right Split"
                    } else {
                        "在右侧分栏打开"
                    },
                    pal,
                )
                .editor_icon("panel-right")
                .on_click(action(|wb, p, w, c| {
                    wb.open_file_in_right_split(p, w, c);
                })),
            )
            .separator()
            .item(
                UiMenuRow::new(
                    "sc-copy-wikilink",
                    if en {
                        "Copy Note Link"
                    } else {
                        "拷贝笔记链接"
                    },
                    pal,
                )
                .editor_icon("link")
                .on_click(action(|wb, p, _, c| {
                    let link = format_note_wikilink(wb.folder_root.as_deref(), p);
                    c.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                    let msg = if wb.prefs.language.is_english() {
                        format!("Copied link {link}")
                    } else {
                        format!("已复制链接 {link}")
                    };
                    wb.show_toast(FeedbackTone::Success, msg, c);
                })),
            )
            .item(
                UiMenuRow::new(
                    "sc-copy-md",
                    if en {
                        "Copy Markdown"
                    } else {
                        "复制 Markdown 内容"
                    },
                    pal,
                )
                .editor_icon("copy")
                .on_click(action(|wb, p, _, c| {
                    let text = wb
                        .tabs
                        .iter()
                        .find(|t| {
                            t.path
                                .as_deref()
                                .is_some_and(|tp| same_workspace_path(tp, p))
                        })
                        .map(|t| t.writer.read(c).markdown_source().to_owned())
                        .ok_or(())
                        .or_else(|_| read_markdown_file(p).map(|loaded| loaded.text));
                    match text {
                        Ok(content) => {
                            c.write_to_clipboard(ClipboardItem::new_string(content));
                            let msg = wb.tool_text("已复制 Markdown 内容", "Copied Markdown");
                            wb.show_toast(FeedbackTone::Success, msg, c);
                        }
                        Err(err) => {
                            wb.show_toast(FeedbackTone::Error, err.to_string(), c);
                        }
                    }
                })),
            )
            .item(
                UiMenuRow::new("sc-export", if en { "Export…" } else { "导出…" }, pal)
                    .editor_icon("export")
                    .on_click(action(|wb, p, w, c| {
                        if let Err(err) = wb.open_file_in_batch(p, false, false, w, c) {
                            wb.show_toast(FeedbackTone::Warning, err, c);
                            return;
                        }
                        wb.open_export_dialog(ExportFormat::TypstPdf, c);
                    })),
            )
            .separator();

        if can_rename {
            menu = menu.item(
                UiMenuRow::new("sc-rename", if en { "Rename…" } else { "重命名…" }, pal)
                    .icon_spacer()
                    .shortcut("F2")
                    .on_click(action(|wb, p, w, c| {
                        if let Err(err) = wb.open_file_in_batch(p, false, false, w, c) {
                            wb.show_toast(FeedbackTone::Warning, err, c);
                            return;
                        }
                        wb.open_rename(w, c);
                    })),
            );
        }

        menu.item(
            UiMenuRow::new(
                "sc-duplicate",
                if en {
                    "Duplicate Note"
                } else {
                    "创建笔记副本"
                },
                pal,
            )
            .icon_spacer()
            .on_click(action(|wb, p, w, c| {
                wb.duplicate_workspace_file(p, w, c);
            })),
        )
        .item(
            UiMenuRow::new("sc-delete", if en { "Delete" } else { "删除" }, pal)
                .editor_icon("trash")
                .danger(true)
                .shortcut("Delete")
                .on_click(action(|wb, p, _, c| {
                    wb.overlay = OverlayKind::DeleteFileConfirm {
                        path: p.to_path_buf(),
                    };
                    c.notify();
                })),
        )
        .separator()
        .item(
            UiMenuRow::new(
                "sc-copy-path",
                if en {
                    "Copy File Path"
                } else {
                    "复制文件路径"
                },
                pal,
            )
            .icon_spacer()
            .on_click(action(|wb, p, _, c| {
                c.write_to_clipboard(ClipboardItem::new_string(display_path(p)));
                let msg = wb.tool_text("已复制文件路径", "Copied file path");
                wb.show_toast(FeedbackTone::Success, msg, c);
            })),
        )
        .item(
            UiMenuRow::new("sc-reveal", reveal_label, pal)
                .editor_icon("folder")
                .on_click(action(|_, p, _, c| {
                    c.reveal_path(&system_open_path(p));
                })),
        )
    }

    pub(super) fn render_workspace_switcher_overlay(
        &self,
        lang: crate::i18n::UiLanguage,
        pal: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = self.build_workspace_switcher_rows(cx);
        let sel_idx = self.ws_switcher_selected.min(rows.len().saturating_sub(1));

        let list_area = if rows.is_empty() {
            let empty_key = if self.prefs.recent_workspaces.is_empty() {
                "workspace.empty"
            } else {
                "workspace.no_match"
            };
            div()
                .w_full()
                .py(px(28.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(Palette::hsla(pal.muted))
                .child(tr(lang, empty_key))
                .into_any_element()
        } else {
            let mut list = div()
                .id("ws-switcher-list")
                .flex()
                .flex_col()
                .gap(px(2.0))
                .max_h(px(300.0))
                .overflow_y_scroll()
                .track_scroll(&self.ws_switcher_scroll);

            for (idx, (ws, is_current, tab_count)) in rows.into_iter().enumerate() {
                let selected = idx == sel_idx;
                let name = Self::workspace_display_name(&ws.path);
                let full_path = display_path(&ws.path);
                let tabs_badge = match tab_count {
                    0 => None,
                    1 => Some(tr(lang, "workspace.one_tab")),
                    n => Some(tr_count(lang, "workspace.tabs_count", n)),
                };

                let pick_path = ws.path.clone();
                let ent_pick = cx.entity();
                let rm_path = ws.path;
                let ent_rm = cx.entity();

                let mut title_row = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::hsla(pal.ink))
                            .child(name),
                    );
                if is_current {
                    title_row = title_row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(Palette::hsla_alpha(pal.accent, 0.14))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(Palette::hsla(pal.accent))
                            .child(tr(lang, "workspace.current_badge")),
                    );
                }
                if let Some(tab_lbl) = tabs_badge {
                    title_row = title_row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(Palette::hsla_alpha(
                                pal.ink,
                                if pal.dark { 0.08 } else { 0.05 },
                            ))
                            .text_size(px(11.0))
                            .text_color(Palette::hsla(pal.muted))
                            .child(tab_lbl),
                    );
                }

                let row = div()
                    .id(("ws-row", idx))
                    .w_full()
                    .rounded(px(7.0))
                    .when(selected, |d| d.bg(Palette::hsla(pal.accent_soft)))
                    .hover(move |s| {
                        s.bg(Palette::hsla(if selected {
                            pal.accent_soft
                        } else {
                            pal.hover
                        }))
                    })
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .pr(px(6.0))
                    .child(
                        div()
                            .id(("ws-pick", idx))
                            .flex_1()
                            .min_w_0()
                            .px(px(10.0))
                            .py(px(7.0))
                            .cursor_pointer()
                            .on_click(move |_, w, cx| {
                                let dir = pick_path.clone();
                                ent_pick.update(cx, |wb, cx| {
                                    wb.switch_to_workspace(dir, w, cx);
                                });
                            })
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(Palette::hsla(if is_current {
                                        pal.accent
                                    } else {
                                        pal.muted
                                    }))
                                    .child(icon("folder").with_size(px(15.0))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.5))
                                    .child(title_row)
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(Palette::hsla(pal.muted))
                                            .child(full_path),
                                    ),
                            ),
                    )
                    .when(!is_current, |d| {
                        d.child(
                            IconButton::new(
                                ("ws-rm", idx),
                                "close",
                                tr(lang, "workspace.remove_tooltip"),
                                pal,
                            )
                            .compact()
                            .quiet()
                            .on_click(move |_, _, cx| {
                                let dir = rm_path.clone();
                                ent_rm.update(cx, |wb, cx| {
                                    if wb.prefs.remove_workspace(&dir) && !wb.preview {
                                        wb.persist_prefs();
                                    }
                                    let remaining = wb.build_workspace_switcher_rows(cx).len();
                                    wb.ws_switcher_selected =
                                        wb.ws_switcher_selected.min(remaining.saturating_sub(1));
                                    cx.notify();
                                });
                            }),
                        )
                    });
                list = list.child(row);
            }

            div()
                .relative()
                .w_full()
                .child(list)
                .vertical_scrollbar(&self.ws_switcher_scroll)
                .into_any_element()
        };

        let ent_d = cx.entity();
        let ent_open = cx.entity();
        let open_folder_hint = self.format_shortcut_hint("open_folder");
        let open_other_label = if open_folder_hint.is_empty() {
            tr(lang, "workspace.open_other")
        } else {
            format!(
                "{} ({})",
                tr(lang, "workspace.open_other"),
                open_folder_hint
            )
        };

        let mut dlg = UiDialog::new("ws-switcher-dlg", tr(lang, "workspace.title"), pal)
            .width(560.0)
            .on_dismiss(move |_, cx| {
                ent_d.update(cx, |wb, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.notify();
                });
            })
            .child(UiTextField::new(&self.ws_switcher_input).search())
            .child(list_area);

        if self.folder_root.is_some() {
            let ent_close = cx.entity();
            dlg = dlg.footer_action(
                UiButton::new("ws-close-cur", tr(lang, "workspace.close_current"), pal).on_click(
                    move |_, w, cx| {
                        ent_close.update(cx, |wb, cx| {
                            wb.close_current_workspace(w, cx);
                        });
                    },
                ),
            );
        }

        dlg = dlg.footer_action(
            UiButton::new("ws-open-other", open_other_label, pal)
                .tone(ButtonTone::Primary)
                .on_click(move |_, w, cx| {
                    ent_open.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.prompt_open_folder(w, cx);
                        cx.notify();
                    });
                }),
        );

        dlg.into_any_element()
    }
}

fn is_markdown_file_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

fn format_note_wikilink(root: Option<&Path>, path: &Path) -> String {
    let rel = root
        .and_then(|r| path.strip_prefix(r).ok())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| display_path(path))
        });
    let stem = rel
        .strip_suffix(".markdown")
        .or_else(|| rel.strip_suffix(".MARKDOWN"))
        .or_else(|| rel.strip_suffix(".md"))
        .or_else(|| rel.strip_suffix(".MD"))
        .unwrap_or(&rel);
    format!("[[{stem}]]")
}

fn next_duplicate_path(path: &Path, en: bool) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("note");
    let ext = path.extension().and_then(|e| e.to_str());
    let suffix = if en { "copy" } else { "副本" };
    let build = |n: usize| {
        let base = if n == 1 {
            format!("{stem} {suffix}")
        } else {
            format!("{stem} {suffix} {n}")
        };
        match ext {
            Some(e) if !e.is_empty() => parent.join(format!("{base}.{e}")),
            _ => parent.join(base),
        }
    };
    let mut seq = 1usize;
    loop {
        let candidate = build(seq);
        if !candidate.exists() {
            return candidate;
        }
        seq += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_selection_includes_open_drafts_in_saved_order() {
        let tabs = [
            (PathBuf::from("unsaved.md"), Some(2)),
            (PathBuf::from("reopened.md"), Some(4)),
            (PathBuf::from("over-limit.md"), None),
        ];
        for selected in [
            None,
            Some(Path::new("missing.md")),
            Some(Path::new("over-limit.md")),
        ] {
            assert_eq!(workspace_selection(&tabs, selected, Some(0)), Some(2));
        }
        assert_eq!(
            workspace_selection(&tabs, Some(Path::new("reopened.md")), Some(0)),
            Some(4)
        );
        assert_eq!(
            workspace_selection(&tabs, Some(Path::new("unsaved.md")), None),
            Some(2)
        );
    }

    #[test]
    fn empty_workspace_keeps_the_current_draft_after_tabs_are_compacted() {
        assert_eq!(workspace_selection(&[], None, Some(3)), Some(3));
        assert_eq!(workspace_selection(&[], None, None), None);
    }

    #[test]
    fn retained_edits_return_to_the_saved_position_without_moving_pins_or_other_drafts() {
        let mut tabs = [9, 11, 3, 5, 1, 4];
        let restored = [
            ("a.md".into(), Some(1)),
            ("b.md".into(), Some(3)),
            ("unavailable.md".into(), None),
            ("c.md".into(), Some(4)),
            ("pinned.md".into(), Some(9)),
        ];
        order_workspace_tabs(
            &mut tabs[1..],
            restored.iter().map(|(_, id)| *id),
            &[],
            |id| *id,
        );
        assert_eq!(tabs, [9, 11, 5, 1, 3, 4]);
        assert_eq!(
            workspace_selection(&restored, Some(Path::new("b.md")), Some(11)),
            Some(3)
        );
    }

    #[test]
    fn recent_files_merge_once_in_reverse_open_order_and_skip_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.md");
        std::fs::write(&a, "a").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let alias = dir.path().join("sub").join("..").join("a.md");
        let b = dir.path().join("b.md");
        let keys = HashSet::from([file_key(&a), file_key(&b)]);
        let old = vec![alias, "older.md".into()];
        let merged = merge_recent_files(vec![a.clone(), b.clone()], &keys, &old);
        assert_eq!(merged, [b, a, PathBuf::from("older.md")]);
        let many = (0..50).map(|i| PathBuf::from(i.to_string())).collect();
        assert_eq!(
            merge_recent_files(many, &keys, &old).len(),
            MAX_RECENT_PATHS
        );
    }

    #[test]
    fn unnamed_tabs_keep_their_relative_positions_when_named_files_are_missing() {
        let mut tabs = [7, 8, 6, 5, 1, 3];
        let files = [Some(1), None, Some(3)];
        let slots = [(1, 6), (1, 7), (2, 8), (3, 5)];
        order_workspace_tabs(&mut tabs, files.into_iter(), &slots, |id| *id);
        assert_eq!(tabs, [1, 6, 7, 8, 3, 5]);
    }

    #[test]
    fn wikilink_formatting_and_duplicate_paths_handle_subfolders_and_collisions() {
        let root = Path::new("docs");
        assert_eq!(
            format_note_wikilink(Some(root), Path::new("docs/sub/architecture.md")),
            "[[sub/architecture]]"
        );
        assert_eq!(
            format_note_wikilink(Some(root), Path::new("docs/notes.markdown")),
            "[[notes]]"
        );
        assert_eq!(
            format_note_wikilink(None, Path::new("other/idea.md")),
            "[[idea]]"
        );

        let dir = tempfile::tempdir().unwrap();
        let orig = dir.path().join("note.md");
        std::fs::write(&orig, "hi").unwrap();
        let zh1 = next_duplicate_path(&orig, false);
        assert_eq!(zh1.file_name().unwrap(), "note 副本.md");
        std::fs::write(&zh1, "hi").unwrap();
        let zh2 = next_duplicate_path(&orig, false);
        assert_eq!(zh2.file_name().unwrap(), "note 副本 2.md");

        let en1 = next_duplicate_path(&orig, true);
        assert_eq!(en1.file_name().unwrap(), "note copy.md");
        std::fs::write(&en1, "hi").unwrap();
        let en2 = next_duplicate_path(&orig, true);
        assert_eq!(en2.file_name().unwrap(), "note copy 2.md");
    }
}
