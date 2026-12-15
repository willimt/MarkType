//! Workspace folder mounting, Zed-style workspace switcher, and per-workspace tab memory.

use super::*;

impl Workbench {
    pub(super) fn open_workspace_folder(&mut self, dir: PathBuf) {
        let dir = normalize_workspace_path(&dir);
        let changed = self
            .folder_root
            .as_deref()
            .is_none_or(|cur| !same_workspace_path(cur, &dir));
        if changed {
            self.collapsed_folders.clear();
        }
        self.folder_entries = scan_workspace_folder(&dir);
        self.folder_root = Some(dir.clone());
        self.sidebar_open = true;
        self.sidebar_folder_expanded = true;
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
        let open_tabs: Vec<PathBuf> = self.tabs.iter().filter_map(|t| t.path.clone()).collect();
        let active_file = self.tabs.get(self.active_tab).and_then(|t| t.path.clone());
        self.prefs
            .save_workspace_tabs(&root, open_tabs, active_file)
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
            self.folder_entries = scan_workspace_folder(&target);
            self.sidebar_open = true;
            self.sidebar_folder_expanded = true;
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
        for i in (0..self.tabs.len()).rev() {
            if !self.tabs[i].is_dirty(cx) {
                self.tabs.remove(i);
            }
        }
        let kept_dirty = self.tabs.len();

        self.folder_root = Some(target.clone());
        self.collapsed_folders.clear();
        self.folder_entries = scan_workspace_folder(&target);
        self.sidebar_open = true;
        self.sidebar_folder_expanded = true;
        self.sidebar_filter_input
            .update(cx, |i, cx| i.set_value("", window, cx));

        let mut restored_existing: Vec<PathBuf> = Vec::new();
        let mut first_restored_idx: Option<usize> = None;
        for p in saved_tabs {
            if self.tabs.len() >= MAX_OPEN_TABS {
                break;
            }
            if self.tabs.iter().any(|t| {
                t.path
                    .as_deref()
                    .is_some_and(|tp| Self::same_file_path(tp, &p))
            }) {
                restored_existing.push(p);
                continue;
            }
            if !p.is_file() {
                continue;
            }
            if let Ok(loaded) = read_markdown_file(&p) {
                if first_restored_idx.is_none() {
                    first_restored_idx = Some(self.tabs.len());
                }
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
                self.record_recent(&p, cx);
                restored_existing.push(p);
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

        let target_active_idx = saved_active
            .as_deref()
            .and_then(|ap| {
                self.tabs.iter().position(|t| {
                    t.path
                        .as_deref()
                        .is_some_and(|tp| Self::same_file_path(tp, ap))
                })
            })
            .or(first_restored_idx)
            .unwrap_or(0);
        self.active_tab = target_active_idx.min(self.tabs.len().saturating_sub(1));
        self.on_active_tab_changed(cx);
        self.tab_scroll.scroll_to_item(self.active_tab);

        let active_after = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.path.clone())
            .filter(|p| {
                restored_existing
                    .iter()
                    .any(|existing| Self::same_file_path(existing, p))
            });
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
        self.show_toast(FeedbackTone::Info, msg, cx);
        cx.notify();
    }

    pub(super) fn close_current_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot_current_workspace_tabs() && !self.preview {
            self.persist_prefs();
        }
        self.folder_root = None;
        self.folder_entries.clear();
        self.collapsed_folders.clear();
        self.sidebar_filter_input
            .update(cx, |i, cx| i.set_value("", window, cx));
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
            .child(UiTextField::new(&self.ws_switcher_input))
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
