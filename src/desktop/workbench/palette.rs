//! Command Palette (`Ctrl+P`) with mode prefixes, fuzzy ranking, and full Shortcuts Help.

use super::*;
use crate::preferences::match_workspace_query;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{ListSizingBehavior, uniform_list};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaletteScope {
    All,
    Commands,
    Headings,
    Files,
}

fn parse_palette_query(raw: &str) -> (PaletteScope, &str) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('>') {
        (PaletteScope::Commands, rest.trim_start())
    } else if let Some(rest) = trimmed.strip_prefix('@') {
        (PaletteScope::Headings, rest.trim_start())
    } else if let Some(rest) = trimmed.strip_prefix('#') {
        (PaletteScope::Files, rest.trim_start())
    } else {
        (PaletteScope::All, trimmed)
    }
}

pub(super) fn move_selection(key: &str, selected: usize, count: usize) -> usize {
    let last = count.saturating_sub(1);
    let current = selected.min(last);
    match key {
        "up" => current.checked_sub(1).unwrap_or(last),
        "down" if current == last => 0,
        "down" => current + 1,
        "pageup" => current.saturating_sub(7),
        "pagedown" => (current + 7).min(last),
        _ => current,
    }
}

impl Workbench {
    pub(super) fn build_command_palette_rows(
        &self,
        cx: &Context<Self>,
    ) -> Vec<(String, String, UiCb)> {
        let english = self.prefs.language.is_english();
        let active_tab_ref = self.tabs.get(self.active_tab);
        let active_mode =
            active_tab_ref.map_or(ViewMode::LivePreview, |tab| tab.writer.read(cx).view_mode());
        let raw_query = self.cmd_palette_input.read(cx).value().to_string();
        let (scope, query) = parse_palette_query(&raw_query);
        let query_norm = query.replace('\\', "/");

        let mut scored: Vec<(u32, usize, String, String, UiCb)> = Vec::new();
        let mut seq = 0usize;
        let mut push_candidate = |label: String, hint: String, cb: UiCb, alt: &str| -> bool {
            if query.is_empty() {
                scored.push((0, seq, label, hint, cb));
                seq += 1;
                return true;
            }
            let s1 = match_workspace_query(&label, alt, query);
            let s2 = match_workspace_query(&label, &hint, &query_norm);
            if let Some(score) = match (s1, s2) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            } {
                scored.push((score, seq, label, hint, cb));
                seq += 1;
                true
            } else {
                false
            }
        };

        // 1. Open Tabs (Files scope or All)
        if matches!(scope, PaletteScope::All | PaletteScope::Files) {
            for (i, title) in self.tab_display_labels().into_iter().enumerate() {
                let tab = &self.tabs[i];
                let title = if tab.path.is_none() {
                    tab.document_identity(cx)
                } else {
                    title
                };
                let ent = cx.entity();
                let prefix = if english {
                    "Switch Tab: "
                } else {
                    "切换文档："
                };
                let alt = tab.path.as_deref().map(display_path).unwrap_or_default();
                push_candidate(
                    format!("{prefix}{title}"),
                    "Tab".into(),
                    Rc::new(move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.switch_to_tab(i, w, cx);
                        });
                    }),
                    &alt,
                );
            }
        }

        // 2. Active Document Headings (Headings scope or All, capped when query is empty)
        if matches!(scope, PaletteScope::All | PaletteScope::Headings)
            && let Some(tab) = active_tab_ref
        {
            let active_headings = tab.writer.read(cx).cached_headings();
            let limit = if query.is_empty() && scope == PaletteScope::All {
                8
            } else {
                usize::MAX
            };
            for &(pos, level, ref title) in active_headings.iter().take(limit) {
                let ent = cx.entity();
                let prefix = if english {
                    "Jump Heading: "
                } else {
                    "跳转标题："
                };
                push_candidate(
                    format!("{prefix}{title}"),
                    format!("H{level}"),
                    Rc::new(move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.remember_location(cx);
                            if let Some(t) = wb.tabs.get(wb.active_tab) {
                                t.writer.update(cx, |v, cx| {
                                    v.jump_to_outline_pos(pos, w, cx);
                                    v.focus(w, cx);
                                });
                            }
                            cx.notify();
                        });
                    }),
                    "",
                );
            }
        }

        // 3. Core Commands & Writing Tools (Commands scope or All)
        if matches!(scope, PaletteScope::All | PaletteScope::Commands) {
            let mut cmd_rows: Vec<(String, String, UiCb)> = Vec::new();
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.new_doc"),
                self.format_shortcut_hint("new_doc"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.new_document(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.open_doc"),
                self.format_shortcut_hint("open_doc"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.prompt_open_file(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.open_folder"),
                self.format_shortcut_hint("open_folder"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.prompt_open_folder(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.save_doc"),
                self.format_shortcut_hint("save_doc"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.save_active_tab(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.save_as"),
                self.format_shortcut_hint("save_as"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.save_tab_at(wb.active_tab, true, w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.save_all"),
                format_shortcut_display("ctrl-alt-s"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.save_all_tabs(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.close_doc"),
                self.format_shortcut_hint("close_doc"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.close_tab_request(wb.active_tab, w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.export_typst"),
                self.format_shortcut_hint("export_typst"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.open_export_dialog(ExportFormat::TypstPdf, cx);
                        wb.sync_export_inputs(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.export_html"),
                self.format_shortcut_hint("export_html"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.open_export_dialog(ExportFormat::Html, cx);
                        wb.sync_export_inputs(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                if english {
                    "Toggle Live Preview / Source View".into()
                } else {
                    "切换即时渲染 / 纯源码视图".into()
                },
                self.format_shortcut_hint("toggle_source"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        let next = if active_mode == ViewMode::Source {
                            ViewMode::LivePreview
                        } else {
                            ViewMode::Source
                        };
                        wb.toggle_view_mode(next, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                if english {
                    "Toggle Reading / Edit Mode".into()
                } else {
                    "切换阅读模式 / 编辑模式".into()
                },
                format_shortcut_display("ctrl-shift-r"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.toggle_reading_mode(cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.toggle_sidebar"),
                self.format_shortcut_hint("toggle_sidebar"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.sidebar_open = !wb.sidebar_open;
                        wb.sidebar_resizing = None;
                        wb.sidebar_resize_hover = false;
                        cx.notify();
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.toggle_toc"),
                format_shortcut_display("ctrl-shift-l"),
                Rc::new(move |window, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.toggle_toc(wb.has_dock_space(window), cx);
                    });
                }),
            ));
            let ent = cx.entity();
            let (move_toc_key, next_toc_pos) = match self.prefs.toc_position {
                TocPosition::Right => ("toc.move_left", TocPosition::Left),
                TocPosition::Left => ("toc.move_right", TocPosition::Right),
            };
            cmd_rows.push((
                tr(self.prefs.language, move_toc_key),
                String::new(),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.set_toc_position(next_toc_pos, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                self.tool_text("折叠全部章节", "Fold All Sections").into(),
                String::new(),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.fold_all_sections(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                self.tool_text("展开全部章节", "Unfold All Sections").into(),
                String::new(),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.unfold_all_sections(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                self.tool_text("切换段落聚焦模式", "Toggle Paragraph Focus")
                    .into(),
                self.format_shortcut_hint("paragraph_focus"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.toggle_paragraph_focus_pref(cx);
                        cx.notify();
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                self.tool_text("切换打字机模式", "Toggle Typewriter Mode")
                    .into(),
                self.format_shortcut_hint("typewriter"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.toggle_typewriter_pref(cx);
                        cx.notify();
                    });
                }),
            ));
            let ent = cx.entity();
            let auto_save_label = if self.prefs.auto_save {
                self.tool_text("关闭修改后自动保存", "Disable Auto-Save on Edit")
            } else {
                self.tool_text("开启修改后自动保存", "Enable Auto-Save on Edit")
            };
            cmd_rows.push((
                auto_save_label.into(),
                String::new(),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.toggle_auto_save_pref(cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                self.tool_text("切换专注模式（隐藏外框）", "Toggle Zen Mode")
                    .into(),
                format_shortcut_display("f11"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.toggle_zen_mode(cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "find.find_placeholder")
                    .trim_end_matches("...")
                    .to_owned(),
                self.format_shortcut_hint("find_replace"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.open_find(false, w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "chrome.search_tooltip"),
                self.format_shortcut_hint("open_replace"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.open_find(true, w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                self.tool_text("切换浅色 / 深色 / 跟随系统", "Cycle Appearance Theme")
                    .into(),
                String::new(),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.prefs.appearance = match wb.prefs.appearance {
                            AppearanceMode::Light => AppearanceMode::Dark,
                            AppearanceMode::Dark => AppearanceMode::System,
                            AppearanceMode::System => AppearanceMode::Light,
                        };
                        wb.persist_prefs();
                        wb.sync_theme(w, cx);
                        cx.notify();
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.switch_workspace"),
                self.format_shortcut_hint("switch_workspace"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.open_workspace_switcher(w, cx);
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.settings"),
                self.format_shortcut_hint("settings"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.open_general_settings();
                        cx.notify();
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.shortcuts_help"),
                self.format_shortcut_hint("shortcuts_help"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::ShortcutsHelp;
                        cx.notify();
                    });
                }),
            ));
            let ent = cx.entity();
            cmd_rows.push((
                tr(self.prefs.language, "menu.check_updates"),
                format!("v{CURRENT_VERSION}"),
                Rc::new(move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.start_update_check(true, false, cx);
                    });
                }),
            ));

            self.append_tools(&mut cmd_rows, cx);
            for (lbl, hint, cb) in cmd_rows {
                push_candidate(lbl, hint, cb, "");
            }
        }

        // 4. Closed workspace files & non-workspace recent files (Files scope or All)
        if matches!(scope, PaletteScope::All | PaletteScope::Files) {
            let mut seen_paths: HashSet<_> = self
                .tabs
                .iter()
                .filter_map(|t| t.path.as_deref())
                .map(crate::preferences::workspace_path_key)
                .collect();

            if let Some(root) = self.folder_root.as_deref() {
                let file_prefix = if english {
                    "Open File: "
                } else {
                    "打开文件："
                };
                let mut added_files = 0usize;
                for entry in self.folder_entries.iter().filter(|e| !e.is_dir) {
                    if query.is_empty() && scope != PaletteScope::Files && added_files >= 15 {
                        break;
                    }
                    let key = crate::preferences::workspace_path_key(&entry.path);
                    if !seen_paths.insert(key) {
                        continue;
                    }
                    let rel_hint = entry
                        .path
                        .strip_prefix(root)
                        .ok()
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|| entry.name.clone());
                    let label = format!("{file_prefix}{}", entry.name);
                    let file_path = entry.path.clone();
                    let ent_f = cx.entity();
                    if push_candidate(
                        label,
                        rel_hint.clone(),
                        Rc::new(move |w, cx| {
                            let path = file_path.clone();
                            ent_f.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                wb.open_selected_file(path, w, cx);
                                cx.notify();
                            });
                        }),
                        &rel_hint,
                    ) {
                        added_files += 1;
                    }
                }
            }

            let recent_prefix = if english {
                "Recent File: "
            } else {
                "最近文件："
            };
            for recent in &self.recent_paths {
                let key = crate::preferences::workspace_path_key(recent);
                if !seen_paths.insert(key) || !recent.is_file() {
                    continue;
                }
                let name = recent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("file")
                    .to_owned();
                let path_disp = display_path(recent);
                let label = format!("{recent_prefix}{name}");
                let target = recent.clone();
                let ent_r = cx.entity();
                push_candidate(
                    label,
                    path_disp.clone(),
                    Rc::new(move |w, cx| {
                        let path = target.clone();
                        ent_r.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.open_selected_file(path, w, cx);
                            cx.notify();
                        });
                    }),
                    &path_disp,
                );
            }
        }

        // 5. Recent Workspaces (All scope)
        if scope == PaletteScope::All {
            let ws_prefix = tr(self.prefs.language, "workspace.switch_prefix");
            for ws in &self.prefs.recent_workspaces {
                if self
                    .folder_root
                    .as_deref()
                    .is_some_and(|cur| same_workspace_path(cur, &ws.path))
                {
                    continue;
                }
                let ws_name = Self::workspace_display_name(&ws.path);
                let label = format!("{ws_prefix}{ws_name}");
                let path_disp = display_path(&ws.path);
                let target_dir = ws.path.clone();
                let ent_ws = cx.entity();
                push_candidate(
                    label,
                    path_disp.clone(),
                    Rc::new(move |w, cx| {
                        let dir = target_dir.clone();
                        ent_ws.update(cx, |wb, cx| {
                            wb.switch_to_workspace(dir, w, cx);
                        });
                    }),
                    &path_disp,
                );
            }
        }

        if !query.is_empty() {
            scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        }
        scored
            .into_iter()
            .map(|(_, _, lbl, hint, cb)| (lbl, hint, cb))
            .collect()
    }

    pub(super) fn render_command_palette_overlay(
        &self,
        lang: crate::i18n::UiLanguage,
        pal: Palette,
        vp_h: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = self.build_command_palette_rows(cx);
        let total_rows = rows.len();
        self.cmd_palette_count.set(total_rows);
        let sel_idx = self.cmd_palette_selected.min(total_rows.saturating_sub(1));
        let raw_query = self.cmd_palette_input.read(cx).value().to_string();
        let (active_scope, stripped_query) = parse_palette_query(&raw_query);
        let stripped_owned = stripped_query.to_owned();
        let fp = pal.floating();
        let english = lang.is_english();

        let list_area = if rows.is_empty() {
            div()
                .w_full()
                .py(px(32.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(Palette::hsla(fp.muted))
                .child(if english {
                    "No matching commands, headings or files"
                } else {
                    "没有匹配的命令、标题或文件"
                })
                .into_any_element()
        } else {
            // Shape only visible rows. Keep every ranked match addressable,
            // even for a long outline or a workspace with thousands of files.
            let sel_bg = fp.nav_selected_bg(false);
            let base = self.cmd_palette_scroll.0.borrow().base_handle.clone();
            let list = uniform_list(
                "cmd-palette-list",
                total_rows,
                cx.processor(move |_, range: std::ops::Range<usize>, _, _| {
                    range
                        .map(|idx| {
                            let (lbl, hint, cb) = rows[idx].clone();
                            let selected = idx == sel_idx;
                            div().h(px(36.)).pb(px(2.)).child(
                                div()
                                    .id(("cp-row", idx))
                                    .h_full()
                                    .px(px(10.0))
                                    .rounded(px(RADIUS_MD))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .cursor_pointer()
                                    .when(selected, |d| d.bg(rgb(sel_bg)))
                                    .hover(move |s| {
                                        s.bg(rgb(if selected { sel_bg } else { fp.hover }))
                                    })
                                    .on_click(move |_, w, cx| cb(w, cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.5))
                                            .font_weight(if selected {
                                                FontWeight::MEDIUM
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(Palette::hsla(fp.ink))
                                            .child(lbl),
                                    )
                                    .when(!hint.is_empty(), |d| {
                                        d.child(UiKbd::new(hint, fp).compact().max_width(210.0))
                                    }),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .with_sizing_behavior(ListSizingBehavior::Infer)
            .size_full()
            .track_scroll(&self.cmd_palette_scroll)
            .px(px(8.0));
            let list_height = (36. * total_rows as f32).min((vp_h - 220.).clamp(144., 324.));
            div()
                .relative()
                .w_full()
                .h(px(list_height))
                .child(list)
                .vertical_scrollbar(&base)
                .into_any_element()
        };

        let scopes: [(PaletteScope, &str, &str); 4] = [
            (PaletteScope::All, if english { "All" } else { "全部" }, ""),
            (
                PaletteScope::Commands,
                if english { "Commands >" } else { "命令 >" },
                "> ",
            ),
            (
                PaletteScope::Headings,
                if english { "Headings @" } else { "标题 @" },
                "@ ",
            ),
            (
                PaletteScope::Files,
                if english { "Files #" } else { "文件 #" },
                "# ",
            ),
        ];
        let mut chip_row = div()
            .px(px(14.0))
            .pt(px(8.0))
            .pb(px(4.0))
            .flex()
            .items_center()
            .gap(px(6.0));
        for (idx, (scope, lbl, prefix)) in scopes.into_iter().enumerate() {
            let is_active = scope == active_scope;
            let ent_scope = cx.entity();
            let rest = stripped_owned.clone();
            let chip_bg = if is_active {
                fp.accent_soft_alpha(if fp.dark { 0.22 } else { 0.12 })
            } else {
                Palette::hsla_alpha(fp.ink, if fp.dark { 0.06 } else { 0.035 })
            };
            let chip_border = if is_active {
                fp.accent_soft_alpha(if fp.dark { 0.45 } else { 0.34 })
            } else {
                transparent_black()
            };
            chip_row = chip_row.child(
                div()
                    .id(("cp-scope-chip", idx))
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded_full()
                    .bg(chip_bg)
                    .border_1()
                    .border_color(chip_border)
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .font_weight(if is_active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(Palette::hsla(if is_active {
                        fp.text_on_tint(fp.accent)
                    } else {
                        fp.quiet_text()
                    }))
                    .hover(move |s| {
                        if !is_active {
                            s.bg(rgb(fp.hover)).text_color(Palette::hsla(fp.ink))
                        } else {
                            s
                        }
                    })
                    .on_click(move |_, w, cx| {
                        let next_val = format!("{prefix}{rest}");
                        ent_scope.update(cx, |wb, cx| {
                            wb.cmd_palette_selected = 0;
                            wb.cmd_palette_input
                                .update(cx, |i, cx| i.set_value(next_val, w, cx));
                            Self::focus_input(&wb.cmd_palette_input, w, cx);
                            cx.notify();
                        });
                    })
                    .child(lbl),
            );
        }

        let legend = div()
            .px(px(14.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(Palette::hsla_alpha(fp.border, 0.45))
            .bg(Palette::hsla_alpha(fp.surface, 0.65))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(11.5))
            .text_color(Palette::hsla(fp.muted))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(UiKbd::new("↑↓", fp).compact())
                            .child(if english { "Select" } else { "选择" }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(UiKbd::new("↵", fp).compact())
                            .child(if english { "Run" } else { "执行" }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(UiKbd::new("Esc", fp).compact())
                            .child(if english { "Close" } else { "关闭" }),
                    ),
            )
            .child(if english {
                en_count(total_rows, "item", "items")
            } else {
                format!("{total_rows} 项")
            });

        let card = div()
            .id("cmd-palette-dlg")
            .w_full()
            .max_w(px(560.0))
            .rounded(px(RADIUS_XL))
            .bg(Palette::hsla(fp.paper))
            .border_1()
            .border_color(pal.floating_border())
            .shadow_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(14.0))
                    .py(px(12.0))
                    .border_b_1()
                    .border_color(Palette::hsla_alpha(fp.border, 0.48))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(UiTextField::new(&self.cmd_palette_input).search()),
                    )
                    .child(UiKbd::new("Esc", fp).compact()),
            )
            .child(chip_row)
            .child(list_area)
            .child(legend);

        let ent_d = cx.entity();
        div()
            .id("cmd-palette-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .px(px(16.0))
            .pt(px((vp_h * 0.08).clamp(16., 76.)))
            .bg(cx.theme().colors.overlay)
            .flex()
            .items_start()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                ent_d.update(cx, |wb, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.notify();
                });
            })
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(card)
            .into_any_element()
    }

    pub(super) fn render_shortcuts_help_overlay(
        &self,
        lang: crate::i18n::UiLanguage,
        pal: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let english = lang.is_english();
        let custom_key = |id: &str, fallback: &str| {
            self.prefs
                .effective_shortcut(id)
                .unwrap_or(fallback)
                .to_owned()
        };

        type ShortcutGroup<'a> = (&'a str, &'a str, Vec<(String, String)>);
        let groups: [ShortcutGroup<'_>; 4] = [
            (
                "文档与标签",
                "Documents & Tabs",
                vec![
                    (tr(lang, "menu.new_doc"), custom_key("new_doc", "ctrl-n")),
                    (tr(lang, "menu.open_doc"), custom_key("open_doc", "ctrl-o")),
                    (
                        tr(lang, "menu.open_folder"),
                        custom_key("open_folder", "ctrl-shift-o"),
                    ),
                    (
                        tr(lang, "menu.switch_workspace"),
                        custom_key("switch_workspace", "ctrl-alt-o"),
                    ),
                    (tr(lang, "menu.save_doc"), custom_key("save_doc", "ctrl-s")),
                    (
                        tr(lang, "menu.save_as"),
                        custom_key("save_as", "ctrl-shift-s"),
                    ),
                    (tr(lang, "menu.save_all"), "ctrl-alt-s".into()),
                    (
                        tr(lang, "menu.close_doc"),
                        custom_key("close_doc", "ctrl-w"),
                    ),
                    (
                        self.tool_text("重新打开关闭的标签", "Reopen Closed Tab")
                            .into(),
                        "ctrl-shift-t".into(),
                    ),
                    (
                        self.tool_text("切换下一 / 上一标签", "Next / Previous Tab")
                            .into(),
                        "ctrl-tab".into(),
                    ),
                    (
                        self.tool_text("直达第 1–9 个标签", "Activate Tab 1–9")
                            .into(),
                        "alt-1".into(),
                    ),
                ],
            ),
            (
                "导航与面板",
                "Navigation & Panels",
                vec![
                    (
                        tr(lang, "menu.command_palette"),
                        custom_key("command_palette", "ctrl-p"),
                    ),
                    (
                        tr(lang, "menu.toggle_sidebar"),
                        custom_key("toggle_sidebar", "ctrl-\\"),
                    ),
                    (tr(lang, "menu.toggle_toc"), "ctrl-shift-l".into()),
                    (
                        self.tool_text("工作区全文搜索", "Workspace Search").into(),
                        "ctrl-shift-f".into(),
                    ),
                    (
                        self.tool_text("返回 / 前进位置", "Navigate Back / Forward")
                            .into(),
                        "ctrl-alt-left".into(),
                    ),
                    (
                        tr(lang, "find.find_placeholder")
                            .trim_end_matches("...")
                            .to_owned(),
                        custom_key("find_replace", "ctrl-f"),
                    ),
                    (
                        tr(lang, "find.replace"),
                        custom_key("open_replace", "ctrl-h"),
                    ),
                    (
                        format!("{} / {}", tr(lang, "find.next"), tr(lang, "find.prev")),
                        "f3".into(),
                    ),
                ],
            ),
            (
                "编辑与阅读模式",
                "Editing & Modes",
                vec![
                    (
                        self.tool_text("切换源码视图", "Toggle Source View").into(),
                        custom_key("toggle_source", "ctrl-shift-m"),
                    ),
                    (
                        self.tool_text("切换只读模式", "Toggle Reading Mode").into(),
                        "ctrl-shift-r".into(),
                    ),
                    (
                        self.tool_text("段落聚焦模式", "Paragraph Focus").into(),
                        custom_key("paragraph_focus", "f8"),
                    ),
                    (
                        self.tool_text("打字机模式", "Typewriter Mode").into(),
                        custom_key("typewriter", "f9"),
                    ),
                    (
                        self.tool_text("专注模式（隐藏外框）", "Zen Mode").into(),
                        "f11".into(),
                    ),
                    (
                        self.tool_text("插入 / 编辑链接", "Insert / Edit Link")
                            .into(),
                        "ctrl-k".into(),
                    ),
                    (
                        self.tool_text("上移 / 下移当前块", "Move Block Up / Down")
                            .into(),
                        "alt-up".into(),
                    ),
                ],
            ),
            (
                "工具、导出与系统",
                "Tools, Export & App",
                vec![
                    (
                        self.tool_text("写作工具箱", "Writing Toolbox").into(),
                        "ctrl-alt-t".into(),
                    ),
                    (
                        self.tool_text("从模板新建", "New from Template").into(),
                        "ctrl-shift-n".into(),
                    ),
                    (
                        self.tool_text("文本片段", "Snippets").into(),
                        "ctrl-alt-j".into(),
                    ),
                    (
                        self.tool_text("本地版本历史", "Local History").into(),
                        "ctrl-alt-h".into(),
                    ),
                    (
                        self.tool_text("图片管理", "Manage Images").into(),
                        "ctrl-alt-i".into(),
                    ),
                    (
                        tr(lang, "menu.export_html"),
                        custom_key("export_html", "ctrl-shift-e"),
                    ),
                    (
                        tr(lang, "menu.export_typst"),
                        custom_key("export_typst", "ctrl-shift-p"),
                    ),
                    (tr(lang, "menu.settings"), custom_key("settings", "ctrl-,")),
                    (
                        tr(lang, "menu.shortcuts_help"),
                        custom_key("shortcuts_help", "ctrl-/"),
                    ),
                    (tr(lang, "menu.quit"), custom_key("quit", "ctrl-q")),
                ],
            ),
        ];

        let mut content = div()
            .id("shortcuts-help-body")
            .max_h(px(400.0))
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(px(14.0));
        for (zh, en, items) in groups {
            let mut grid = div().grid().grid_cols(2).gap(px(8.0));
            for (lbl, binding) in items {
                grid = grid.child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(Palette::hsla(pal.surface))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.0))
                                .text_color(Palette::hsla(pal.ink))
                                .child(lbl),
                        )
                        .child(UiKbd::new(format_shortcut_display(&binding), pal).keycap()),
                );
            }
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::hsla(pal.accent))
                            .child(if english { en } else { zh }),
                    )
                    .child(grid),
            );
        }

        let ent_d = cx.entity();
        UiDialog::new("shortcuts-dlg", tr(lang, "menu.shortcuts_help"), pal)
            .width(660.0)
            .on_dismiss(move |_, cx| {
                ent_d.update(cx, |wb, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.notify();
                });
            })
            .child(content)
            .footer_action(
                UiButton::new(
                    "sc-help-customize",
                    tr(lang, "settings.customize_shortcuts"),
                    pal,
                )
                .tone(ButtonTone::Secondary)
                .on_click(cx.listener(|wb, _, _, cx| {
                    wb.open_font_picker = None;
                    wb.overlay = OverlayKind::Settings(SettingsTab::Shortcuts);
                    cx.notify();
                })),
            )
            .footer_action(
                UiButton::new("sc-help-close", tr(lang, "dialogs.close"), pal)
                    .tone(ButtonTone::Primary)
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.overlay = OverlayKind::None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn reaches_last_heading_and_clamps_after_filtering() {
        let headings: Vec<_> = (1..=1000).map(|i| format!("章节 {i}")).collect();
        let (scope, query) = parse_palette_query("@ 章节 1000");
        assert!(scope == PaletteScope::Headings);
        assert!(match_workspace_query(&headings[999], "H2", query).is_some());
        assert_eq!(move_selection("up", 0, headings.len()), 999);
        assert_eq!(move_selection("down", 999, headings.len()), 0);
        assert_eq!(move_selection("pagedown", 998, headings.len()), 999);
        assert_eq!(move_selection("pageup", 999, 2), 0);
        assert_eq!(move_selection("down", 999, 0), 0);
        assert_eq!(move_selection("up", 999, 0), 0);
    }
}
