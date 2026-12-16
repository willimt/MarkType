//! One keyboard-accessible panel with virtualized results and rename previews.

use super::*;
use crate::desktop::ui::ButtonScale;
use gpui_kit::{ListSizingBehavior, ScrollStrategy, uniform_list};
use search::Row;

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
            format!("{count} outgoing links"),
            format!("本文链接 · {count} 处"),
        ),
        _ => label(
            en,
            format!("{groups} files · {count} matches"),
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
            "up" | "down" if panel.page != Page::Rename => {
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
                                            format!("{count} links"),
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
        let toggle =
            |id: &'static str, text: &'static str, hint: &'static str, selected: bool, new_page| {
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
                            p.page = new_page;
                            Self::focus_input(&p.input, window, cx);
                            wb.schedule_knowledge(false, cx);
                        }
                    }))
            };
        let controls = div().w_full().flex().items_center().gap(px(8.0)).child(
            div()
                .flex_1()
                .min_w_0()
                .child(UiTextField::new(&panel.input)),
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
            Page::Rename => controls,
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
        let title = match panel.page {
            Page::Search { .. } => label(en, "Workspace search", "全文搜索").to_owned(),
            Page::Links { .. } => format!(
                "{}  ·  {}",
                label(en, "Document links", "文稿链接"),
                panel.workspace.current().title
            ),
            Page::Rename => label(en, "Rename and update links", "重命名并更新链接").to_owned(),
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
        let mut height = 32.0;
        let mut apply = false;
        match &panel.result {
            Some(Ok(Output::Results(results))) => {
                count = results.rows.len();
                apply = !results.hits.is_empty();
                dialog = dialog.child(muted(status(panel, results), pal));
            }
            Some(Ok(Output::Rename(plan))) => {
                let changed = plan.count();
                let files = plan.changes.len();
                let name = panel.workspace.short_path(&plan.new);
                let summary = label(
                    en,
                    format!("Rename to {name} · {files} files · {changed} link destinations"),
                    format!("重命名为 {name} · 涉及 {files} 篇文稿 · 更新 {changed} 处链接"),
                );
                dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Info, summary, pal));
                count = files;
                height = 54.0;
                apply = true;
            }
            Some(Err(error)) => {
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
                        "Enter a new name to preview changes to this workspace.",
                        "输入新名称，预览当前工作区内的引用变更。",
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
        if panel.result.is_some() {
            dialog = dialog.footer_action(
                UiButton::new("knowledge-refresh", label(en, "Refresh", "刷新"), pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, _, cx| wb.schedule_knowledge(false, cx))),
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
