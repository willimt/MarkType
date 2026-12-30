//! One keyboard-accessible panel with virtualized results and rename previews.

use super::*;
use crate::desktop::ui::ButtonScale;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{ListSizingBehavior, ScrollStrategy, uniform_list};
use search::Row;
use std::io::Write;
use std::path::Component;

fn muted(text: impl Into<String>, pal: Palette) -> Div {
    div()
        .text_size(px(12.5))
        .text_color(Palette::hsla(pal.muted))
        .child(text.into())
}

fn status(panel: &Panel, results: &search::Results) -> String {
    let en = panel.workspace.en;
    let count = results.hits.len();
    let groups = results.groups;
    let mut parts = vec![match panel.page {
        Page::Links { outgoing: true } => label(
            en,
            en_count(count, "outgoing link", "outgoing links"),
            format!("本文链接 · {count} 处"),
        ),
        _ => label(
            en,
            format!(
                "{} · {}",
                en_count(groups, "file", "files"),
                en_count(count, "match", "matches")
            ),
            format!("{groups} 篇文稿 · {count} 处匹配"),
        ),
    }];
    if panel.workspace.root.is_none() {
        parts.push(label(en, "Open documents only", "仅已打开文稿").into());
    }
    if results.limited {
        parts.push(
            label(
                en,
                "Limit reached. Refine your search.",
                "已达显示上限，请缩小范围。",
            )
            .into(),
        );
    }
    let skipped = results.skipped;
    if skipped > 0 {
        parts.push(label(
            en,
            format!("{skipped} unreadable"),
            format!("{skipped} 项无法读取"),
        ));
    }
    let missing = results.unresolved;
    if missing > 0 {
        parts.push(label(
            en,
            format!("{missing} unresolved"),
            format!("{missing} 处未解析"),
        ));
    }
    parts.join("  ·  ")
}

impl Workbench {
    pub(in crate::desktop::workbench) fn knowledge_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &mut self.knowledge.panel else {
            return;
        };
        if panel.committing {
            cx.stop_propagation();
            return;
        }
        if panel.input.read(cx).is_composing() {
            return;
        }
        let key = ev.keystroke.key.as_str();
        match key {
            "escape" => {
                self.close_knowledge(window, cx);
                cx.stop_propagation();
            }
            "enter" | "return" if matches!(panel.page, Page::Ambiguous { .. }) => {
                let sel = panel.selected;
                self.open_knowledge_hit(sel, window, cx);
                cx.stop_propagation();
            }
            "up" | "down" if panel.page != Page::Rename => {
                if let Page::Ambiguous { candidates, .. } = &panel.page
                    && !candidates.is_empty()
                {
                    let last = candidates.len() - 1;
                    panel.selected = if key == "up" {
                        panel.selected.checked_sub(1).unwrap_or(last)
                    } else if panel.selected == last {
                        0
                    } else {
                        panel.selected + 1
                    };
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if let Some(Ok(Output::Results(results))) = &panel.result
                    && !results.hits.is_empty()
                {
                    let last = results.hits.len() - 1;
                    panel.selected = if key == "up" {
                        panel.selected.checked_sub(1).unwrap_or(last)
                    } else if panel.selected == last {
                        0
                    } else {
                        panel.selected + 1
                    };
                    if let Some(row) = results
                        .rows
                        .iter()
                        .position(|row| matches!(row, Row::Hit(i) if *i == panel.selected))
                    {
                        let row = if panel.selected == 0 { 0 } else { row };
                        panel.scroll.scroll_to_item(row, ScrollStrategy::Center);
                    }
                    cx.notify();
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    pub(in crate::desktop::workbench) fn create_missing_note_on_disk(
        &mut self,
        raw_url: &str,
        base_dir: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Result<PathBuf, String> {
        let en = self.prefs.language.is_english();
        let invalid = || {
            label(
                en,
                "Cannot create note: target path is invalid or outside the workspace.",
                "无法创建文稿：目标路径无效或位于工作区外。",
            )
            .to_owned()
        };
        let path_part = raw_url.trim().split(['#', '?']).next().unwrap_or_default();
        let decoded = crate::export::percent_decode_path(path_part).replace('\\', "/");
        if decoded.is_empty()
            || !links::local_target(path_part)
            || decoded.starts_with('/')
            || decoded.contains([':', '<', '>', '"', '|', '?', '*'])
            || decoded.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        let base_dir = base_dir
            .map(Path::to_path_buf)
            .or_else(|| {
                self.tabs
                    .get(self.active_tab)
                    .and_then(|t| t.path.as_deref())
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
            })
            .or_else(|| self.folder_root.clone())
            .ok_or_else(invalid)?;
        let mut target = base_dir;
        for comp in Path::new(&decoded).components() {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !target.pop() {
                        return Err(invalid());
                    }
                }
                Component::Normal(seg) => {
                    let s = seg.to_str().ok_or_else(invalid)?;
                    if s.is_empty() || s.starts_with('.') || s.ends_with('.') {
                        return Err(invalid());
                    }
                    target.push(seg);
                }
                _ => return Err(invalid()),
            }
        }
        if !links::markdown(&target) {
            target = target.with_added_extension("md");
        }
        if let Some(root) = &self.folder_root
            && !links::key(&target).starts_with(links::key(root))
        {
            return Err(invalid());
        }
        if target.exists() {
            return Ok(target);
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let stem = target
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled");
        let mut file = std::fs::File::create_new(&target).map_err(|e| e.to_string())?;
        file.write_all(format!("# {stem}\n\n").as_bytes())
            .map_err(|e| e.to_string())?;
        drop(file);
        self.refresh_folder(cx);
        Ok(target)
    }

    pub(in crate::desktop::workbench) fn create_missing_note(
        &mut self,
        raw_url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let target = self.create_missing_note_on_disk(raw_url, None, cx)?;
        self.open_selected_file(target, window, cx);
        Ok(())
    }

    fn save_dirty_and_retry_rename(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let mut had_error = false;
        for idx in 0..self.tabs.len() {
            if !self.tabs[idx].is_dirty(cx)
                || self.tabs[idx].path.is_none()
                || self.tabs[idx].conflict
            {
                continue;
            }
            let path = self.tabs[idx].path.clone().unwrap();
            let raw = self.tabs[idx]
                .writer
                .update(cx, |v, _| v.snapshot_markdown());
            let text = self.format_content_for_save(raw);
            let res = crate::storage::save_named_document(
                &path,
                &text,
                self.tabs[idx].file.as_ref(),
                &self.draft_images_dir(),
                &self.tabs[idx].writer.read(cx).draft_assets,
            );
            match res {
                Ok(snapshot) => {
                    self.tabs[idx].mark_saved(snapshot, text, cx);
                }
                Err(err) => {
                    had_error = true;
                    let name = self.tabs[idx].document_identity(cx);
                    self.show_toast(FeedbackTone::Error, format!("{name} · {err}"), cx);
                }
            }
        }
        if !had_error {
            let ws = Arc::new(Workspace::capture(self, cx));
            if let Some(panel) = &mut self.knowledge.panel {
                panel.workspace = ws;
            }
            self.schedule_knowledge(false, cx);
        }
    }

    pub(super) fn open_knowledge_hit(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlay != OverlayKind::Knowledge {
            return;
        }
        let Some(panel) = &self.knowledge.panel else {
            return;
        };
        if let Page::Ambiguous {
            fragment,
            candidates,
            ..
        } = &panel.page
        {
            let Some(path) = candidates.get(index).cloned() else {
                return;
            };
            let landing = Landing::Heading(fragment.clone());
            self.close_knowledge(window, cx);
            self.open_selected_at(path, landing, window, cx);
            return;
        }
        let Some(Ok(Output::Results(results))) = &panel.result else {
            return;
        };
        let Some(hit) = results.hits.get(index) else {
            return;
        };
        let path = hit.path.clone();
        let tab = hit.tab.and_then(|id| self.tab_index(id));
        let landing = hit.landing.clone();
        self.close_knowledge(window, cx);
        self.navigate_to_hit(path, tab, landing, window, cx);
    }

    pub(super) fn navigate_to_hit(
        &mut self,
        path: Option<PathBuf>,
        tab: Option<usize>,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.open {
            self.find.open = false;
            self.find.clear_results();
            self.tabs[self.active_tab]
                .writer
                .update(cx, |w, cx| w.clear_search_highlights(cx));
        }
        if let Some(idx) = tab {
            self.land_in_tab(idx, landing, window, cx);
        } else if let Some(path) = path {
            self.open_selected_at(path, landing, window, cx);
        }
    }

    fn knowledge_rows(
        &self,
        range: Range<usize>,
        pal: Palette,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(panel) = &self.knowledge.panel else {
            return Vec::new();
        };
        let Some(Ok(content)) = &panel.result else {
            return Vec::new();
        };
        let en = panel.workspace.en;
        range
            .filter_map(|row| {
                let result = match content {
                    Output::Rename(plan) => {
                        let change = plan.changes.get(row)?;
                        let count = change.count();
                        let name = panel.workspace.short_path(&change.original.path);
                        let sample = change.example().map_or_else(
                            || label(en, "File name only", "仅更改文件名").to_owned(),
                            |(a, b)| format!("{a}  →  {b}"),
                        );
                        div()
                            .h(px(54.0))
                            .w_full()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .px(px(10.0))
                            .border_b_1()
                            .border_color(Palette::hsla_alpha(pal.border, 0.55))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_size(px(13.0))
                                            .child(name),
                                    )
                                    .child(muted(
                                        label(
                                            en,
                                            en_count(count, "link", "links"),
                                            format!("{count} 处链接"),
                                        ),
                                        pal,
                                    )),
                            )
                            .child(muted(sample, pal).truncate())
                            .into_any_element()
                    }
                    Output::Results(results) => match *results.rows.get(row)? {
                        Row::Header(index) => {
                            let name = results.hits.get(index)?.group.as_ref()?;
                            div()
                                .h(px(32.0))
                                .w_full()
                                .flex()
                                .items_center()
                                .px(px(10.0))
                                .text_color(Palette::hsla(pal.ink))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(div().min_w_0().truncate().child(name.clone()))
                                .into_any_element()
                        }
                        Row::Hit(index) => {
                            let hit = results.hits.get(index)?;
                            let selected = index == panel.selected;
                            div()
                                .id(("knowledge-hit", index))
                                .h(px(32.0))
                                .w_full()
                                .px(px(10.0))
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .text_color(Palette::hsla(pal.ink))
                                .when(selected, |d| d.bg(Palette::hsla_alpha(pal.accent, 0.13)))
                                .hover(|s| s.bg(Palette::hsla_alpha(pal.accent, 0.10)))
                                .child(muted(hit.line.to_string(), pal).w(px(54.0)).flex_shrink_0())
                                .child(
                                    div()
                                        .max_w(px(214.0))
                                        .min_w_0()
                                        .truncate()
                                        .child(hit.before.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w(px(260.0))
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(Palette::hsla(pal.accent))
                                        .child(hit.matched.clone()),
                                )
                                .child(div().min_w_0().flex_1().truncate().child(hit.after.clone()))
                                .on_click(cx.listener(move |wb, _, w, cx| {
                                    wb.open_knowledge_hit(index, w, cx)
                                }))
                                .into_any_element()
                        }
                    },
                };
                Some(result)
            })
            .collect()
    }

    fn query_controls(&self, panel: &Panel, pal: Palette, cx: &Context<Self>) -> Div {
        let en = panel.workspace.en;
        let toggle = |id: &'static str,
                      text: &'static str,
                      hint: &'static str,
                      selected: bool,
                      new_page: Page| {
            UiButton::new(id, text, pal)
                .tone(if selected {
                    ButtonTone::Primary
                } else {
                    ButtonTone::Secondary
                })
                .scale(ButtonScale::Sm)
                .tooltip(hint)
                .on_click(cx.listener(move |wb, _, window, cx| {
                    if let Some(p) = &mut wb.knowledge.panel
                        && !p.committing
                    {
                        p.page = new_page.clone();
                        Self::focus_input(&p.input, window, cx);
                        wb.schedule_knowledge(false, cx);
                    }
                }))
        };
        let controls = div().w_full().flex().items_center().gap(px(8.0)).child(
            div()
                .flex_1()
                .min_w_0()
                .child(if matches!(panel.page, Page::Search { .. }) {
                    UiTextField::new(&panel.input).search()
                } else {
                    UiTextField::new(&panel.input)
                }),
        );
        match panel.page {
            Page::Search { case, regex } => controls
                .child(toggle(
                    "knowledge-case",
                    "Aa",
                    label(en, "Match case", "区分大小写"),
                    case,
                    Page::Search { case: !case, regex },
                ))
                .child(toggle(
                    "knowledge-regex",
                    ".*",
                    label(en, "Regular expression", "正则表达式"),
                    regex,
                    Page::Search {
                        case,
                        regex: !regex,
                    },
                )),
            Page::Links { outgoing } => controls
                .child(toggle(
                    "knowledge-in",
                    label(en, "Backlinks", "引用本文"),
                    label(en, "Links to this document", "其他文稿中指向本文的链接"),
                    !outgoing,
                    Page::Links { outgoing: false },
                ))
                .child(toggle(
                    "knowledge-out",
                    label(en, "Outgoing", "本文链接"),
                    label(
                        en,
                        "Follow links in this document",
                        "打开本文引用的其他文稿",
                    ),
                    outgoing,
                    Page::Links { outgoing: true },
                )),
            Page::Rename | Page::Ambiguous { .. } => controls,
        }
    }

    pub(in crate::desktop::workbench) fn render_knowledge(
        &mut self,
        pal: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(panel) = &self.knowledge.panel else {
            return div().into_any_element();
        };
        let en = panel.workspace.en;
        let title = match &panel.page {
            Page::Search { .. } => label(en, "Workspace search", "全文搜索").to_owned(),
            Page::Links { .. } => format!(
                "{}  ·  {}",
                label(en, "Document links", "文稿链接"),
                panel.workspace.current().title
            ),
            Page::Rename => label(en, "Rename and update links", "重命名并更新引用").to_owned(),
            Page::Ambiguous { target, .. } => label(
                en,
                format!("Disambiguate link · {target}"),
                format!("选择目标文稿 · {target}"),
            ),
        };
        let mut dialog = UiDialog::new("workspace-knowledge", title, pal).width(680.0);
        if panel.committing {
            return dialog
                .child(muted(
                    label(
                        en,
                        "Checking the preview and writing changes…",
                        "正在核对预览并写入更改…",
                    ),
                    pal,
                ))
                .into_any_element();
        }
        let ent = cx.entity();
        dialog = dialog.on_dismiss(move |w, cx| {
            ent.update(cx, |wb, cx| wb.close_knowledge(w, cx));
        });
        if let Page::Ambiguous { candidates, .. } = &panel.page {
            let max_h = (f32::from(window.viewport_size().height) - 300.0).clamp(120.0, 360.0);
            let mut list = div()
                .id("ambiguous-list")
                .w_full()
                .max_h(px(max_h))
                .flex()
                .flex_col()
                .gap(px(4.));
            for (idx, cand) in candidates.iter().enumerate() {
                let short = panel.workspace.short_path(cand);
                let selected = idx == panel.selected;
                list = list.child(
                    div()
                        .id(("ambiguous-cand", idx))
                        .h(px(34.0))
                        .px(px(10.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .text_size(px(13.0))
                        .text_color(Palette::hsla(pal.ink))
                        .when(selected, |d| d.bg(Palette::hsla_alpha(pal.accent, 0.13)))
                        .hover(|h| h.bg(Palette::hsla_alpha(pal.accent, 0.10)))
                        .on_click(cx.listener(move |wb, _, w, cx| {
                            wb.open_knowledge_hit(idx, w, cx);
                        }))
                        .child(short),
                );
            }
            return dialog
                .child(muted(
                    label(
                        en,
                        "Multiple notes match this link. Choose which document to open:",
                        "有多篇文稿匹配该短名称，请选择要打开的文稿：",
                    ),
                    pal,
                ))
                .child(list.overflow_y_scrollbar())
                .footer_action(
                    UiButton::new("knowledge-close", label(en, "Cancel", "取消"), pal)
                        .on_click(cx.listener(|wb, _, w, cx| wb.close_knowledge(w, cx))),
                )
                .footer_action(
                    UiButton::new("knowledge-open", label(en, "Open", "打开"), pal)
                        .tone(ButtonTone::Primary)
                        .on_click(cx.listener(|wb, _, w, cx| {
                            if let Some(panel) = &wb.knowledge.panel {
                                wb.open_knowledge_hit(panel.selected, w, cx);
                            }
                        })),
                )
                .into_any_element();
        }
        if panel.page == Page::Rename {
            let title = &panel.workspace.current().title;
            dialog = dialog.child(
                muted(
                    label(
                        en,
                        format!("Current file · {title}"),
                        format!("当前文件 · {title}"),
                    ),
                    pal,
                )
                .truncate(),
            );
        }
        dialog = dialog.child(self.query_controls(panel, pal, cx));
        let mut count = 0;
        let height = 32.0;
        let mut apply = false;
        let mut missing_items: Vec<search::MissingLink> = Vec::new();
        let mut rename_error = false;
        match &panel.result {
            Some(Ok(Output::Results(results))) => {
                count = results.rows.len();
                apply = !results.hits.is_empty();
                if matches!(panel.page, Page::Links { outgoing: true })
                    && !results.missing_links.is_empty()
                {
                    missing_items = results.missing_links.clone();
                }
                dialog = dialog.child(muted(status(panel, results), pal));
            }
            Some(Ok(Output::Rename(plan))) => {
                let changed = plan.count();
                let files = plan.changes.len();
                let name = panel.workspace.short_path(&plan.new);
                let summary = label(
                    en,
                    format!(
                        "Rename to {name} · {} · {}",
                        en_count(files, "file", "files"),
                        en_count(changed, "link destination", "link destinations")
                    ),
                    format!("重命名为 {name} · 涉及 {files} 篇文稿 · 更新 {changed} 处链接"),
                );
                dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Info, summary, pal));
                let max_h = (f32::from(window.viewport_size().height) - 320.0).clamp(120.0, 388.0);
                let mut list = div()
                    .id("rename-diff-list")
                    .w_full()
                    .max_h(px(max_h))
                    .flex()
                    .flex_col()
                    .gap(px(4.));
                for (row_idx, change) in plan.changes.iter().enumerate() {
                    let c_cnt = change.count();
                    let cname = panel.workspace.short_path(&change.original.path);
                    let expanded = panel.expanded_rename.contains(&row_idx);
                    let mut card = div()
                        .id(("rename-row", row_idx))
                        .w_full()
                        .flex()
                        .flex_col()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(Palette::hsla_alpha(pal.border, 0.55))
                        .cursor_pointer()
                        .hover(|h| h.bg(Palette::hsla_alpha(pal.accent, 0.06)))
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            if let Some(p) = &mut wb.knowledge.panel {
                                if !p.expanded_rename.remove(&row_idx) {
                                    p.expanded_rename.insert(row_idx);
                                }
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_size(px(13.0))
                                        .child(format!(
                                            "{} {cname}",
                                            if expanded { "▾" } else { "▸" }
                                        )),
                                )
                                .child(muted(
                                    label(
                                        en,
                                        en_count(c_cnt, "link", "links"),
                                        format!("{c_cnt} 处链接"),
                                    ),
                                    pal,
                                )),
                        );
                    if expanded {
                        let pairs = change.all_examples();
                        if pairs.is_empty() {
                            card = card
                                .child(muted(label(en, "File rename only", "仅更改文件名"), pal));
                        } else {
                            for (a, b) in pairs {
                                card = card.child(
                                    div()
                                        .pl(px(14.0))
                                        .pt(px(2.0))
                                        .text_size(px(12.0))
                                        .text_color(Palette::hsla(pal.muted))
                                        .truncate()
                                        .child(format!("{a}  →  {b}")),
                                );
                            }
                        }
                    } else {
                        let sample = change.example().map_or_else(
                            || label(en, "File name only", "仅更改文件名").to_owned(),
                            |(a, b)| format!("{a}  →  {b}"),
                        );
                        card = card.child(muted(sample, pal).pl(px(14.0)).truncate());
                    }
                    list = list.child(card);
                }
                dialog = dialog.child(list.overflow_y_scrollbar());
                apply = true;
            }
            Some(Err(error)) => {
                rename_error = panel.page == Page::Rename;
                dialog = dialog.child(UiInlineNotice::new(
                    FeedbackTone::Warning,
                    error.clone(),
                    pal,
                ));
            }
            None => {
                let message = if panel.job.is_some() {
                    label(en, "Scanning workspace…", "正在检索工作区…")
                } else if panel.page == Page::Rename {
                    label(
                        en,
                        "Enter a new name or subfolder/name to move or rename across this workspace.",
                        "输入新名称或 目录/文件名，预览当前工作区内的重命名与移动变更。",
                    )
                } else if panel.workspace.root.is_some() {
                    label(
                        en,
                        "Search the workspace and open documents, including unsaved edits.",
                        "搜索工作区和已打开文稿，包含尚未保存的更改。",
                    )
                } else {
                    label(
                        en,
                        "Search all open documents. Open a folder to include more files.",
                        "当前仅搜索已打开文稿。打开文件夹可搜索整个工作区。",
                    )
                };
                dialog = dialog.child(muted(message, pal));
            }
        }
        if count > 0 {
            let max_h = (f32::from(window.viewport_size().height) - 320.0).clamp(120.0, 388.0);
            let base = panel.scroll.0.borrow().base_handle.clone();
            let list = uniform_list(
                "knowledge-results",
                count,
                cx.processor(move |wb, range, _, cx| wb.knowledge_rows(range, pal, cx)),
            )
            .with_sizing_behavior(ListSizingBehavior::Infer)
            .size_full()
            .track_scroll(&panel.scroll)
            .pr(px(8.0));
            dialog = dialog.child(
                div()
                    .relative()
                    .w_full()
                    .h(px((height * count as f32).min(max_h)))
                    .child(list)
                    .vertical_scrollbar(&base),
            );
        }
        if !missing_items.is_empty() {
            let mut mlist = div()
                .id("missing-links-list")
                .w_full()
                .max_h(px(140.0))
                .flex()
                .flex_col()
                .gap(px(4.));
            for (mi, m) in missing_items.into_iter().enumerate() {
                let target_url = m.raw_url.clone();
                mlist = mlist.child(
                    div()
                        .h(px(30.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(Palette::hsla(pal.surface))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(muted(format!("L{}", m.line), pal).w(px(40.0)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(Palette::hsla(pal.ink))
                                .child(if m.wiki {
                                    format!("[[{}]]", m.raw_url)
                                } else {
                                    format!("{} → {}", m.label, m.raw_url)
                                }),
                        )
                        .child(
                            UiButton::new(("create-missing", mi), label(en, "Create", "创建"), pal)
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Secondary)
                                .on_click(cx.listener(move |wb, _, w, cx| {
                                    match wb.create_missing_note(&target_url, w, cx) {
                                        Ok(()) => wb.close_knowledge(w, cx),
                                        Err(err) => wb.show_toast(FeedbackTone::Error, err, cx),
                                    }
                                })),
                        ),
                );
            }
            dialog = dialog
                .child(
                    div()
                        .pt(px(4.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Palette::hsla(pal.muted))
                        .child(label(en, "Unresolved local links", "未创建的本地链接")),
                )
                .child(mlist.overflow_y_scrollbar());
        }
        if matches!(panel.page, Page::Search { .. } | Page::Links { .. }) {
            dialog = dialog.footer_action(
                UiButton::new(
                    "knowledge-dock",
                    if self.has_dock_space(window) {
                        label(en, "Dock to sidebar", "停靠到侧栏")
                    } else {
                        label(en, "Float panel", "浮动面板")
                    },
                    pal,
                )
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(|wb, _, w, cx| wb.dock_from_knowledge_modal(w, cx))),
            );
        }
        if panel.result.is_some() {
            dialog = dialog.footer_action(
                UiButton::new("knowledge-refresh", label(en, "Refresh", "刷新"), pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, _, cx| wb.schedule_knowledge(false, cx))),
            );
        }
        let has_dirty_saved = rename_error
            && self
                .tabs
                .iter()
                .any(|t| t.is_dirty(cx) && t.path.is_some() && !t.conflict);
        if has_dirty_saved {
            dialog = dialog.footer_action(
                UiButton::new(
                    "knowledge-save-retry",
                    label(en, "Save dirty tabs & retry", "保存已修改文稿并重试"),
                    pal,
                )
                .tone(ButtonTone::Secondary)
                .on_click(cx.listener(|wb, _, w, cx| wb.save_dirty_and_retry_rename(w, cx))),
            );
        }
        dialog = dialog.footer_action(
            UiButton::new("knowledge-close", label(en, "Cancel", "取消"), pal)
                .on_click(cx.listener(|wb, _, w, cx| wb.close_knowledge(w, cx))),
        );
        if panel.page == Page::Rename {
            dialog = dialog.footer_action(
                UiButton::new(
                    "knowledge-apply",
                    label(en, "Rename and update", "确认重命名并更新"),
                    pal,
                )
                .tone(ButtonTone::Primary)
                .disabled(!apply)
                .on_click(cx.listener(|wb, _, w, cx| wb.commit_rename(w, cx))),
            );
        } else {
            dialog = dialog.footer_action(
                UiButton::new("knowledge-open", label(en, "Open", "打开"), pal)
                    .tone(ButtonTone::Primary)
                    .disabled(!apply)
                    .on_click(cx.listener(|wb, _, w, cx| {
                        if let Some(panel) = &wb.knowledge.panel {
                            wb.open_knowledge_hit(panel.selected, w, cx);
                        }
                    })),
            );
        }
        dialog.into_any_element()
    }
}
