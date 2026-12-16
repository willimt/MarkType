//! Command Palette (`Ctrl+P`) with quick workspace file search and Shortcuts Help modal.

use super::*;

impl Workbench {
    pub(super) fn build_command_palette_rows(
        &self,
        cx: &Context<Self>,
    ) -> Vec<(String, String, UiCb)> {
        let english = self.prefs.language.is_english();
        let active_tab_ref = self.tabs.get(self.active_tab);
        let (active_headings, active_mode) = if let Some(tab) = active_tab_ref {
            let c = tab.writer.read(cx);
            (c.cached_headings(), c.view_mode())
        } else {
            (Rc::default(), ViewMode::LivePreview)
        };
        let query = self
            .cmd_palette_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let query_path = query.replace('\\', "/");

        let mut rows: Vec<(String, String, UiCb)> = Vec::new();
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
            rows.push((
                format!("{prefix}{title}"),
                "Tab".into(),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.switch_to_tab(i, w, cx);
                    });
                }),
            ));
        }
        for &(pos, level, ref title) in active_headings.iter() {
            let ent = cx.entity();
            let prefix = if english {
                "Jump Heading: "
            } else {
                "跳转标题："
            };
            rows.push((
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
            ));
        }
        {
            let ent = cx.entity();
            rows.push((
                tr(self.prefs.language, "menu.export_typst"),
                self.format_shortcut_hint("export_typst"),
                Rc::new(move |w, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.open_export_dialog(ExportFormat::TypstPdf, cx);
                        wb.sync_export_inputs(w, cx);
                    });
                }),
            ));
            let ent2 = cx.entity();
            rows.push((
                tr(self.prefs.language, "menu.export_html"),
                self.format_shortcut_hint("export_html"),
                Rc::new(move |w, cx| {
                    ent2.update(cx, |wb, cx| {
                        wb.open_export_dialog(ExportFormat::Html, cx);
                        wb.sync_export_inputs(w, cx);
                    });
                }),
            ));
            let ent3 = cx.entity();
            rows.push((
                if english {
                    "Toggle Live Preview / Source View".into()
                } else {
                    "切换即时渲染 / 纯源码视图".into()
                },
                self.format_shortcut_hint("toggle_source"),
                Rc::new(move |_, cx| {
                    ent3.update(cx, |wb, cx| {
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
            let ent4 = cx.entity();
            rows.push((
                if english {
                    "Toggle Reading / Edit Mode".into()
                } else {
                    "切换阅读模式 / 编辑模式".into()
                },
                format_shortcut_display("ctrl-shift-r"),
                Rc::new(move |_, cx| {
                    ent4.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.toggle_reading_mode(cx);
                    });
                }),
            ));
            let ent5 = cx.entity();
            rows.push((
                tr(self.prefs.language, "menu.toggle_toc"),
                format_shortcut_display("ctrl-shift-l"),
                Rc::new(move |window, cx| {
                    ent5.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        let vp_w = f32::from(window.viewport_size().width);
                        let sb_w = if wb.sidebar_open {
                            clamp_sidebar_width(wb.prefs.sidebar_width, vp_w) + PANEL_DIVIDER_WIDTH
                        } else {
                            0.0
                        };
                        let available = vp_w - sb_w;
                        let canvas_w = available - wb.reference_width(available);
                        wb.toggle_toc(canvas_w >= DOCKED_TOC_MIN_WIDTH, cx);
                    });
                }),
            ));
            let ent_toc_side = cx.entity();
            let (move_toc_key, next_toc_pos) = match self.prefs.toc_position {
                TocPosition::Right => ("toc.move_left", TocPosition::Left),
                TocPosition::Left => ("toc.move_right", TocPosition::Right),
            };
            rows.push((
                tr(self.prefs.language, move_toc_key),
                String::new(),
                Rc::new(move |_, cx| {
                    ent_toc_side.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        wb.set_toc_position(next_toc_pos, cx);
                    });
                }),
            ));
            let ent6 = cx.entity();
            rows.push((
                tr(self.prefs.language, "menu.switch_workspace"),
                self.format_shortcut_hint("switch_workspace"),
                Rc::new(move |w, cx| {
                    ent6.update(cx, |wb, cx| {
                        wb.open_workspace_switcher(w, cx);
                    });
                }),
            ));
            let ent7 = cx.entity();
            rows.push((
                tr(self.prefs.language, "menu.check_updates"),
                format!("v{CURRENT_VERSION}"),
                Rc::new(move |_, cx| {
                    ent7.update(cx, |wb, cx| {
                        wb.start_update_check(true, false, cx);
                    });
                }),
            ));
        }

        self.append_tools(&mut rows, cx);
        let mut filtered: Vec<(String, String, UiCb)> = rows
            .into_iter()
            .filter(|(l, _, _)| query.is_empty() || l.to_lowercase().contains(&query))
            .collect();

        // Append closed workspace files for fast keyboard navigation (`Ctrl+P`).
        if let Some(root) = self.folder_root.as_deref() {
            let file_prefix = if english {
                "Open File: "
            } else {
                "打开文件："
            };
            let open_paths: HashSet<_> = self
                .tabs
                .iter()
                .filter_map(|t| t.path.as_deref())
                .map(crate::preferences::workspace_path_key)
                .collect();
            let mut added_files = 0usize;
            for entry in self.folder_entries.iter().filter(|e| !e.is_dir) {
                if query.is_empty() && added_files >= 15 {
                    break;
                }
                if open_paths.contains(&crate::preferences::workspace_path_key(&entry.path)) {
                    continue;
                }
                let rel_hint = entry
                    .path
                    .strip_prefix(root)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| entry.name.clone());
                let label = format!("{file_prefix}{}", entry.name);
                if !query.is_empty()
                    && !label.to_lowercase().contains(&query)
                    && !rel_hint.to_lowercase().contains(&query_path)
                {
                    continue;
                }
                added_files += 1;
                let file_path = entry.path.clone();
                let ent_f = cx.entity();
                filtered.push((
                    label,
                    rel_hint,
                    Rc::new(move |w, cx| {
                        let path = file_path.clone();
                        ent_f.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.open_selected_file(path, w, cx);
                            cx.notify();
                        });
                    }),
                ));
            }
        }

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
            let path_norm = path_disp.replace('\\', "/").to_lowercase();
            if !query.is_empty()
                && !label.to_lowercase().contains(&query)
                && !path_norm.contains(&query_path)
            {
                continue;
            }
            let target_dir = ws.path.clone();
            let ent_ws = cx.entity();
            filtered.push((
                label,
                path_disp,
                Rc::new(move |w, cx| {
                    let dir = target_dir.clone();
                    ent_ws.update(cx, |wb, cx| {
                        wb.switch_to_workspace(dir, w, cx);
                    });
                }),
            ));
        }

        filtered
    }

    pub(super) fn render_command_palette_overlay(
        &self,
        lang: crate::i18n::UiLanguage,
        pal: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = self.build_command_palette_rows(cx);
        let sel_idx = self.cmd_palette_selected.min(rows.len().saturating_sub(1));

        let list_area = if rows.is_empty() {
            div()
                .w_full()
                .py(px(28.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.0))
                .text_color(Palette::hsla(pal.muted))
                .child(if lang.is_english() {
                    "No matching commands or files"
                } else {
                    "未找到匹配的命令或文件"
                })
                .into_any_element()
        } else {
            let mut list = div()
                .id("cmd-palette-list")
                .flex()
                .flex_col()
                .gap(px(2.0))
                .max_h(px(280.0))
                .overflow_y_scroll()
                .track_scroll(&self.cmd_palette_scroll);
            for (idx, (lbl, hint, cb)) in rows.into_iter().enumerate() {
                let selected = idx == sel_idx;
                list = list.child(
                    div()
                        .id(("cp-row", idx))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(Palette::hsla(pal.accent_soft)))
                        .hover(move |s| s.bg(Palette::hsla(pal.hover)))
                        .on_click(move |_, w, cx| cb(w, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.5))
                                .text_color(Palette::hsla(pal.ink))
                                .child(lbl),
                        )
                        .when(!hint.is_empty(), |d| {
                            d.child(UiKbd::new(hint, pal).max_width(210.0))
                        }),
                );
            }

            div()
                .relative()
                .w_full()
                .child(list)
                .vertical_scrollbar(&self.cmd_palette_scroll)
                .into_any_element()
        };

        let ent_d = cx.entity();
        UiDialog::new("cmd-palette-dlg", tr(lang, "menu.command_palette"), pal)
            .width(520.0)
            .on_dismiss(move |_, cx| {
                ent_d.update(cx, |wb, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.notify();
                });
            })
            .child(UiTextField::new(&self.cmd_palette_input))
            .child(list_area)
            .into_any_element()
    }

    pub(super) fn render_shortcuts_help_overlay(
        &self,
        lang: crate::i18n::UiLanguage,
        pal: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut grid = div().grid().grid_cols(2).gap(px(8.0));
        for spec in CUSTOMIZABLE_SHORTCUTS {
            let lbl = if lang.is_english() {
                spec.label_en
            } else {
                spec.label_zh
            };
            let key = self
                .prefs
                .effective_shortcut(spec.id)
                .unwrap_or(spec.default_win);
            grid = grid.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(Palette::hsla(pal.surface))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(Palette::hsla(pal.ink))
                            .child(lbl),
                    )
                    .child(UiKbd::new(format_shortcut_display(key), pal).keycap()),
            );
        }
        let ent_d = cx.entity();
        UiDialog::new("shortcuts-dlg", tr(lang, "menu.shortcuts_help"), pal)
            .width(620.0)
            .on_dismiss(move |_, cx| {
                ent_d.update(cx, |wb, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.notify();
                });
            })
            .child(grid)
            .footer_action(
                UiButton::new(
                    "sc-help-customize",
                    tr(lang, "settings.customize_shortcuts"),
                    pal,
                )
                .tone(ButtonTone::Ghost)
                .icon(IconName::Settings)
                .on_click(cx.listener(|wb, _, window, cx| {
                    wb.sync_export_templates();
                    wb.open_font_picker = None;
                    wb.overlay = OverlayKind::Settings(SettingsTab::Shortcuts);
                    window.focus(&wb.wb_focus, cx);
                    cx.notify();
                })),
            )
            .footer_action(
                UiButton::new("sc-help-ok", tr(lang, "dialogs.close"), pal)
                    .tone(ButtonTone::Primary)
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.overlay = OverlayKind::None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}
