//! Dockable Links and Workspace Search tabs inside the right/left side tool panel.

use super::*;
use crate::desktop::ui::{ButtonScale, UiTextField};
use gpui_kit::component::scroll::ScrollableElement;

const DOCK_ROW_LIMIT: usize = 80;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop::workbench) enum SidePanelTab {
    #[default]
    Outline,
    Links,
    Search,
}

impl Knowledge {
    pub(in crate::desktop::workbench) fn dock_input_focused(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dock_tab == SidePanelTab::Search
            && self
                .dock_search_input
                .as_ref()
                .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(in crate::desktop::workbench) fn dock_composing(&self, cx: &App) -> bool {
        self.dock_tab == SidePanelTab::Search
            && self
                .dock_search_input
                .as_ref()
                .is_some_and(|i| i.read(cx).is_composing())
    }
}

impl Workbench {
    fn ensure_dock_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.knowledge.dock_search_input {
            return input.clone();
        }
        let en = self.prefs.language.is_english();
        let initial = self
            .knowledge
            .last_search
            .as_ref()
            .map(|(q, _, _)| q.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(label(en, "Search workspace", "搜索工作区文稿"))
                .default_value(initial)
        });
        cx.subscribe_in(&input, window, |wb, input, event: &InputEvent, _, cx| {
            if wb.knowledge.dock_search_input.as_ref() == Some(input)
                && matches!(event, InputEvent::Change)
            {
                wb.schedule_dock_search(true, cx);
            }
        })
        .detach();
        self.knowledge.dock_search_input = Some(input.clone());
        input
    }

    pub(in crate::desktop::workbench) fn set_side_panel_tab(
        &mut self,
        tab: SidePanelTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.knowledge.dock_tab = tab;
        self.toc_pinned = true;
        self.prefs.toc_pinned = Some(true);
        self.persist_prefs();
        match tab {
            SidePanelTab::Outline => {}
            SidePanelTab::Links => {
                self.knowledge.dock_links_key = None;
                self.ensure_dock_links_fresh(cx);
            }
            SidePanelTab::Search => {
                let input = self.ensure_dock_search_input(window, cx);
                Self::focus_input(&input, window, cx);
                if !input.read(cx).value().trim().is_empty()
                    && self.knowledge.dock_search_result.is_none()
                    && self.knowledge.dock_search_job.is_none()
                {
                    self.schedule_dock_search(false, cx);
                }
            }
        }
        cx.notify();
    }

    pub(in crate::desktop::workbench) fn dock_from_knowledge_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.knowledge.panel else {
            return;
        };
        let page = panel.page.clone();
        let query = panel.input.read(cx).value().to_string();
        self.close_knowledge(window, cx);
        match page {
            Page::Search { .. } => {
                let input = self.ensure_dock_search_input(window, cx);
                input.update(cx, |i, cx| i.set_value(query, window, cx));
                self.set_side_panel_tab(SidePanelTab::Search, window, cx);
                self.schedule_dock_search(false, cx);
            }
            Page::Links { outgoing } => {
                self.knowledge.dock_links_outgoing = outgoing;
                self.set_side_panel_tab(SidePanelTab::Links, window, cx);
            }
            Page::Rename | Page::Ambiguous { .. } => {}
        }
    }

    pub(in crate::desktop::workbench) fn ensure_dock_links_fresh(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let rev = tab.writer.read(cx).editor.document.revision();
        let key = (
            tab.id,
            rev,
            self.knowledge.dock_links_outgoing,
            self.folder_entries.len(),
        );
        if self.knowledge.dock_links_key == Some(key) {
            return;
        }
        self.knowledge.dock_links_key = Some(key);
        let ws = Arc::new(Workspace::capture(self, cx));
        let outgoing = self.knowledge.dock_links_outgoing;
        let ticket = Arc::new(());
        let current = Arc::downgrade(&ticket);
        self.knowledge.dock_links_job = Some(ticket);
        cx.spawn(async move |this, cx| {
            let worker = current.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let cancelled = || worker.strong_count() == 0;
                    search::run(&ws, Page::Links { outgoing }, "", &cancelled)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if current.strong_count() > 0 {
                    wb.knowledge.dock_links_job = None;
                    wb.knowledge.dock_links_result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::desktop::workbench) fn schedule_dock_search(
        &mut self,
        debounce: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = &self.knowledge.dock_search_input else {
            return;
        };
        let query = input.read(cx).value().to_string();
        self.knowledge.last_search = (!query.is_empty()).then(|| (query.clone(), false, false));
        self.knowledge.dock_search_job = None;
        self.knowledge.dock_search_result = None;
        cx.notify();
        if query.is_empty() {
            return;
        }
        let ws = Arc::new(Workspace::capture(self, cx));
        let ticket = Arc::new(());
        let current = Arc::downgrade(&ticket);
        self.knowledge.dock_search_job = Some(ticket);
        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
            }
            if current.strong_count() == 0 {
                return;
            }
            let worker = current.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let cancelled = || worker.strong_count() == 0;
                    search::run(
                        &ws,
                        Page::Search {
                            case: false,
                            regex: false,
                        },
                        &query,
                        &cancelled,
                    )
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if current.strong_count() > 0 {
                    wb.knowledge.dock_search_job = None;
                    wb.knowledge.dock_search_result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_dock_hit(
        &mut self,
        path: Option<PathBuf>,
        tab_id: Option<usize>,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = tab_id.and_then(|id| self.tab_index(id));
        self.navigate_to_hit(path, tab, landing, window, cx);
    }

    pub(in crate::desktop::workbench) fn render_dock_links(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let en = self.prefs.language.is_english();
        let outgoing = self.knowledge.dock_links_outgoing;
        let toggle = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                UiButton::new("dock-links-in", label(en, "Backlinks", "反向引用"), pal)
                    .scale(ButtonScale::Sm)
                    .tone(if !outgoing {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    })
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.knowledge.dock_links_outgoing = false;
                        wb.knowledge.dock_links_key = None;
                        wb.ensure_dock_links_fresh(cx);
                        cx.notify();
                    })),
            )
            .child(
                UiButton::new("dock-links-out", label(en, "Outgoing", "本文链接"), pal)
                    .scale(ButtonScale::Sm)
                    .tone(if outgoing {
                        ButtonTone::Primary
                    } else {
                        ButtonTone::Secondary
                    })
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.knowledge.dock_links_outgoing = true;
                        wb.knowledge.dock_links_key = None;
                        wb.ensure_dock_links_fresh(cx);
                        cx.notify();
                    })),
            );

        let mut list = div()
            .id("dock-links-list")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.0));

        match &self.knowledge.dock_links_result {
            None if self.knowledge.dock_links_job.is_some() => {
                list = list.child(
                    div()
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .text_color(rgb(pal.muted))
                        .child(label(en, "Scanning links…", "正在检索链接…")),
                );
            }
            None => {}
            Some(Err(err)) => {
                list = list.child(
                    div()
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .text_color(rgb(pal.danger))
                        .child(err.clone()),
                );
            }
            Some(Ok(results)) => {
                if results.hits.is_empty() && results.missing_links.is_empty() {
                    list = list.child(
                        div()
                            .py(px(6.0))
                            .text_size(px(12.0))
                            .text_color(rgb(pal.muted))
                            .child(if outgoing {
                                label(en, "No outgoing links.", "当前文稿暂无本地外链。")
                            } else {
                                label(en, "No backlinks found.", "暂无其他文稿引用此文。")
                            }),
                    );
                } else {
                    for (idx, hit) in results.hits.iter().take(DOCK_ROW_LIMIT).enumerate() {
                        let path = hit.path.clone();
                        let tab = hit.tab;
                        let landing = hit.landing.clone();
                        let doc_label = hit.group.clone().unwrap_or_default();
                        let preview = format!("{}{}{}", hit.before, hit.matched, hit.after);
                        list = list.child(
                            div()
                                .id(("dock-link-hit", idx))
                                .w_full()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(Palette::hsla(pal.hover)))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .when(!doc_label.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(pal.accent))
                                            .truncate()
                                            .child(format!("{doc_label} · L{}", hit.line)),
                                    )
                                })
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(rgb(pal.ink))
                                        .truncate()
                                        .child(preview),
                                )
                                .on_click(cx.listener(move |wb, _, w, cx| {
                                    wb.open_dock_hit(path.clone(), tab, landing.clone(), w, cx);
                                })),
                        );
                    }
                    if outgoing && !results.missing_links.is_empty() {
                        list = list.child(
                            div()
                                .pt(px(6.0))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(pal.muted))
                                .child(label(en, "Unresolved", "未创建的本地链接")),
                        );
                        for (mi, missing) in results.missing_links.iter().take(20).enumerate() {
                            let url = missing.raw_url.clone();
                            let title = if missing.wiki {
                                format!("[[{}]]", missing.raw_url)
                            } else {
                                missing.raw_url.clone()
                            };
                            list = list.child(
                                div()
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(rgb(pal.surface))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .text_color(rgb(pal.ink))
                                            .child(title),
                                    )
                                    .child(
                                        UiButton::new(
                                            ("dock-create-missing", mi),
                                            label(en, "Create", "创建"),
                                            pal,
                                        )
                                        .scale(ButtonScale::Sm)
                                        .tone(ButtonTone::Secondary)
                                        .on_click(
                                            cx.listener(move |wb, _, _, cx| {
                                                match wb.create_missing_note_on_disk(&url, None, cx)
                                                {
                                                    Ok(_) => {
                                                        wb.knowledge.dock_links_key = None;
                                                        wb.ensure_dock_links_fresh(cx);
                                                        cx.notify();
                                                    }
                                                    Err(err) => {
                                                        wb.show_toast(FeedbackTone::Error, err, cx)
                                                    }
                                                }
                                            }),
                                        ),
                                    ),
                            );
                        }
                    }
                }
            }
        }

        div()
            .flex_1()
            .min_h_0()
            .px(px(12.0))
            .pt(px(4.0))
            .pb(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(toggle)
            .child(list.overflow_y_scrollbar())
            .child(
                UiButton::new(
                    "dock-links-open-modal",
                    label(en, "Open full panel", "打开完整面板"),
                    pal,
                )
                .scale(ButtonScale::Sm)
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(|wb, _, w, cx| wb.open_backlinks(w, cx))),
            )
            .into_any_element()
    }

    pub(in crate::desktop::workbench) fn render_dock_search(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let en = self.prefs.language.is_english();
        let search_box: AnyElement = if let Some(input) = &self.knowledge.dock_search_input {
            UiTextField::new(input).small().search().into_any_element()
        } else {
            UiButton::new(
                "dock-search-activate",
                label(
                    en,
                    "Click to search workspace…",
                    "点击输入工作区搜索关键词…",
                ),
                pal,
            )
            .full_width()
            .tone(ButtonTone::Secondary)
            .on_click(cx.listener(|wb, _, w, cx| {
                wb.set_side_panel_tab(SidePanelTab::Search, w, cx);
            }))
            .into_any_element()
        };

        let mut list = div()
            .id("dock-search-list")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.0));

        match &self.knowledge.dock_search_result {
            None if self.knowledge.dock_search_job.is_some() => {
                list = list.child(
                    div()
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .text_color(rgb(pal.muted))
                        .child(label(en, "Searching…", "正在搜索…")),
                );
            }
            None => {
                list = list.child(
                    div()
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .text_color(rgb(pal.muted))
                        .child(label(
                            en,
                            "Search open tabs and workspace Markdown files.",
                            "在当前打开文稿与工作区 Markdown 文件中搜索。",
                        )),
                );
            }
            Some(Err(err)) => {
                list = list.child(
                    div()
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .text_color(rgb(pal.danger))
                        .child(err.clone()),
                );
            }
            Some(Ok(results)) => {
                let status_line = label(
                    en,
                    format!("{} files · {} matches", results.groups, results.hits.len()),
                    format!("{} 篇 · {} 处匹配", results.groups, results.hits.len()),
                );
                list = list.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(pal.muted))
                        .child(status_line),
                );
                for (idx, hit) in results.hits.iter().take(DOCK_ROW_LIMIT).enumerate() {
                    let path = hit.path.clone();
                    let tab = hit.tab;
                    let landing = hit.landing.clone();
                    let preview = format!("{}{}{}", hit.before, hit.matched, hit.after);
                    let group = hit.group.clone();
                    list = list.child(
                        div()
                            .id(("dock-search-hit", idx))
                            .w_full()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(Palette::hsla(pal.hover)))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .when_some(group, |d, g| {
                                d.child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(pal.accent))
                                        .truncate()
                                        .child(g),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_size(px(12.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(pal.muted))
                                            .child(format!("L{}", hit.line)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(rgb(pal.ink))
                                            .child(preview),
                                    ),
                            )
                            .on_click(cx.listener(move |wb, _, w, cx| {
                                wb.open_dock_hit(path.clone(), tab, landing.clone(), w, cx);
                            })),
                    );
                }
            }
        }

        div()
            .flex_1()
            .min_h_0()
            .px(px(12.0))
            .pt(px(4.0))
            .pb(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(search_box)
            .child(list.overflow_y_scrollbar())
            .child(
                UiButton::new(
                    "dock-search-open-modal",
                    label(en, "Open full panel", "打开完整面板"),
                    pal,
                )
                .scale(ButtonScale::Sm)
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(|wb, _, w, cx| wb.open_workspace_search(w, cx))),
            )
            .into_any_element()
    }
}
