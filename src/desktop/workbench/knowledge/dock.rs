//! The same search and link filters are available in a dock or a floating panel.

use super::*;
use crate::desktop::ui::{ButtonScale, UiTextField};

const DOCK_ROW_LIMIT: usize = 80;
const MISSING_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop::workbench) enum SidePanelTab {
    #[default]
    Outline,
    Links,
    Search,
}

// Only the visible page owns results. Query text and options survive switching
// pages, closing a panel, or moving between a dialog and the sidebar.
#[derive(Default)]
pub(super) struct Dock {
    search: Option<(String, bool, bool)>,
    filter: String,
    outgoing: bool,
    input: Option<Entity<InputState>>,
    version: Option<(usize, u64, bool)>,
    job: Option<Arc<()>>,
    result: Option<Result<search::Results, String>>,
    selected: usize,
    scroll: ScrollHandle,
}

impl Dock {
    fn set_query(&mut self, page: Page, query: String) -> Option<SidePanelTab> {
        match page {
            Page::Search { case, regex } => {
                self.search = Some((query, case, regex));
                Some(SidePanelTab::Search)
            }
            Page::Links { outgoing } => {
                self.filter = query;
                self.outgoing = outgoing;
                Some(SidePanelTab::Links)
            }
            _ => None,
        }
    }

    fn query(&self, tab: SidePanelTab) -> Option<(Page, String)> {
        match tab {
            SidePanelTab::Outline => None,
            SidePanelTab::Links => Some((
                Page::Links {
                    outgoing: self.outgoing,
                },
                self.filter.clone(),
            )),
            SidePanelTab::Search => {
                let (text, case, regex) = self.search.clone().unwrap_or_default();
                Some((Page::Search { case, regex }, text))
            }
        }
    }

    fn invalidate(&mut self) {
        self.job = None;
        self.result = None;
        self.version = None;
        self.selected = 0;
        self.scroll = ScrollHandle::new();
    }
}

impl Knowledge {
    pub(in crate::desktop::workbench) fn invalidate_dock(&mut self) {
        self.dock.invalidate();
    }

    pub(in crate::desktop::workbench) fn reset_dock_inputs(&mut self) {
        self.dock.input = None;
        self.dock.invalidate();
    }

    pub(in crate::desktop::workbench) fn dock_input_focused(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.dock
            .input
            .as_ref()
            .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(in crate::desktop::workbench) fn dock_composing(&self, cx: &App) -> bool {
        self.dock
            .input
            .as_ref()
            .is_some_and(|i| i.read(cx).is_composing())
    }
}

impl Workbench {
    fn ensure_dock_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.knowledge.dock.input.is_some() {
            return;
        }
        let tab = self.knowledge.dock_tab;
        if tab == SidePanelTab::Search && self.knowledge.dock.search.is_none() {
            self.knowledge
                .dock
                .search
                .clone_from(&self.knowledge.last_search);
        }
        let Some((_, text)) = self.knowledge.dock.query(tab) else {
            return;
        };
        let en = self.prefs.language.is_english();
        let hint = if tab == SidePanelTab::Search {
            label(en, "Search files", "搜索工作区文稿")
        } else {
            label(en, "Filter links", "筛选链接")
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(text)
        });
        cx.subscribe_in(
            &input,
            window,
            |wb, input, event: &InputEvent, window, cx| {
                if wb.knowledge.dock.input.as_ref() != Some(input) || input.read(cx).is_composing()
                {
                    return;
                }
                match event {
                    InputEvent::Change => {
                        if let Some((page, _)) = wb.knowledge.dock.query(wb.knowledge.dock_tab) {
                            wb.knowledge
                                .dock
                                .set_query(page, input.read(cx).value().to_string());
                            wb.schedule_dock(true, cx);
                        }
                    }
                    InputEvent::PressEnter { .. } if wb.overlay == OverlayKind::None => {
                        wb.open_dock_hit(wb.knowledge.dock.selected, window, cx);
                    }
                    _ => {}
                }
            },
        )
        .detach();
        self.knowledge.dock.input = Some(input);
    }

    pub(in crate::desktop::workbench) fn set_side_panel_tab(
        &mut self,
        tab: SidePanelTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab != self.knowledge.dock_tab {
            self.knowledge.reset_dock_inputs();
        }
        self.knowledge.dock_tab = tab;
        self.toc_hover = false;
        if self.has_dock_space(window) {
            self.toc_pinned = true;
            self.toc_narrow_open = false;
            if self.prefs.toc_pinned != Some(true) {
                self.prefs.toc_pinned = Some(true);
                self.persist_prefs();
            }
        } else {
            self.toc_narrow_open = true;
        }
        self.ensure_dock_input(window, cx);
        if let Some(input) = &self.knowledge.dock.input {
            Self::focus_input(input, window, cx);
            self.schedule_dock(false, cx);
        } else {
            self.focus_tab(self.active_tab, window, cx);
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
        if panel.committing || panel.input.read(cx).is_composing() {
            return;
        }
        let query = panel.input.read(cx).value().to_string();
        let Some(tab) = self.knowledge.dock.set_query(panel.page.clone(), query) else {
            return;
        };
        self.knowledge.reset_dock_inputs();
        self.close_knowledge(window, cx);
        self.set_side_panel_tab(tab, window, cx);
    }

    fn dock_version(&self, cx: &App) -> Option<(usize, u64, bool)> {
        let tab = self.tabs.get(self.active_tab)?;
        Some((
            tab.id,
            tab.writer.read(cx).editor.document.revision(),
            tab.path.is_some(),
        ))
    }

    pub(in crate::desktop::workbench) fn sync_dock_visibility(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !visible
            || self.knowledge.dock_tab == SidePanelTab::Outline
            || (self.knowledge.dock_tab == SidePanelTab::Links
                && self
                    .tabs
                    .get(self.active_tab)
                    .is_none_or(|t| t.path.is_none()))
        {
            if self.knowledge.dock_input_focused(window, cx) {
                self.focus_tab(self.active_tab, window, cx);
            }
            if self.knowledge.dock.input.is_some() {
                self.knowledge.reset_dock_inputs();
            }
            return;
        }
        self.ensure_dock_input(window, cx);
        let version = self.dock_version(cx);
        if self.knowledge.dock.version != version {
            self.schedule_dock(true, cx);
        }
    }

    fn schedule_dock(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let tab = self.knowledge.dock_tab;
        self.knowledge.invalidate_dock();
        let Some((page, query)) = self.knowledge.dock.query(tab) else {
            return;
        };
        let Some(version) = self.dock_version(cx) else {
            return;
        };
        self.knowledge.dock.version = Some(version);
        cx.notify();
        if let Page::Search { case, regex } = page {
            self.knowledge.last_search = Some((query.clone(), case, regex));
            if query.is_empty() {
                return;
            }
        } else if !version.2 {
            return;
        }
        // Capture unsaved buffers only after typing settles. Dropping a ticket
        // cancels both a pending timer and an older scan of a previous folder.
        let ticket = Arc::new(());
        let current = Arc::downgrade(&ticket);
        self.knowledge.dock.job = Some(ticket);
        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
            }
            if current.strong_count() == 0 {
                return;
            }
            let Ok(Some(ws)) = this.update(cx, |wb, cx| {
                (current.strong_count() > 0 && wb.dock_version(cx) == Some(version))
                    .then(|| Workspace::capture(wb, cx))
            }) else {
                return;
            };
            let worker = current.clone();
            let result = cx
                .background_executor()
                .spawn(
                    async move { search::run(&ws, page, &query, &|| worker.strong_count() == 0) },
                )
                .await;
            let _ = this.update(cx, |wb, cx| {
                if current.strong_count() > 0 && wb.dock_version(cx) == Some(version) {
                    wb.knowledge.dock.job = None;
                    wb.knowledge.dock.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_dock_hit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(results)) = &self.knowledge.dock.result else {
            return;
        };
        let Some(hit) = results.hits.get(index) else {
            return;
        };
        let tab = hit.tab.and_then(|id| self.tab_index(id));
        let (path, landing) = (hit.path.clone(), hit.landing.clone());
        self.toc_narrow_open = false;
        self.navigate_to_hit(path, tab, landing, window, cx);
    }

    pub(in crate::desktop::workbench) fn handle_dock_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.knowledge.dock_input_focused(window, cx) || self.knowledge.dock_composing(cx) {
            return false;
        }
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.toc_narrow_open = false;
            self.focus_tab(self.active_tab, window, cx);
            cx.notify();
            return true;
        }
        let dock = &mut self.knowledge.dock;
        let Some(Ok(results)) = &dock.result else {
            return false;
        };
        let count = results.hits.len().min(DOCK_ROW_LIMIT);
        if count == 0 || !matches!(key, "up" | "down") {
            return false;
        }
        dock.selected = if key == "up" {
            (dock.selected + count - 1) % count
        } else {
            (dock.selected + 1) % count
        };
        dock.scroll.scroll_to_item(dock.selected);
        cx.notify();
        true
    }

    fn dock_toggle(
        id: &'static str,
        text: &'static str,
        tip: &'static str,
        selected: bool,
        page: Page,
        pal: Palette,
        cx: &Context<Self>,
    ) -> UiButton {
        UiButton::new(id, text, pal)
            .scale(ButtonScale::Sm)
            .tone(if selected {
                ButtonTone::Primary
            } else {
                ButtonTone::Secondary
            })
            .tooltip(tip)
            .on_click(cx.listener(move |wb, _, w, cx| {
                if let Some(input) = &wb.knowledge.dock.input {
                    let query = input.read(cx).value().to_string();
                    Self::focus_input(input, w, cx);
                    wb.knowledge.dock.set_query(page.clone(), query);
                    wb.schedule_dock(false, cx);
                }
            }))
    }

    pub(in crate::desktop::workbench) fn render_dock_results(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let en = self.prefs.language.is_english();
        let dock = &self.knowledge.dock;
        let tab = self.knowledge.dock_tab;
        let mut body = div()
            .flex_1()
            .min_h_0()
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.));
        let muted = |text: String| {
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(rgb(pal.muted))
                .child(text)
        };
        if tab == SidePanelTab::Links
            && self
                .tabs
                .get(self.active_tab)
                .is_none_or(|t| t.path.is_none())
        {
            return body
                .child(muted(search::unsaved_links_message(en).to_owned()))
                .into_any_element();
        }
        let Some(input) = &dock.input else {
            return body.into_any_element();
        };
        let Some((page, _)) = dock.query(tab) else {
            return body.into_any_element();
        };
        let controls = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(4.))
            .flex_shrink_0();
        let controls = match page {
            Page::Search { case, regex } => controls
                .child(Self::dock_toggle(
                    "dock-case",
                    "Aa",
                    label(en, "Match case", "区分大小写"),
                    case,
                    Page::Search { case: !case, regex },
                    pal,
                    cx,
                ))
                .child(Self::dock_toggle(
                    "dock-regex",
                    ".*",
                    label(en, "Regular expression", "正则表达式"),
                    regex,
                    Page::Search {
                        case,
                        regex: !regex,
                    },
                    pal,
                    cx,
                )),
            Page::Links { outgoing } => controls
                .child(Self::dock_toggle(
                    "dock-links-in",
                    label(en, "Backlinks", "引用本文"),
                    label(en, "Links to this document", "其他文稿中指向本文的链接"),
                    !outgoing,
                    Page::Links { outgoing: false },
                    pal,
                    cx,
                ))
                .child(Self::dock_toggle(
                    "dock-links-out",
                    label(en, "Outgoing", "本文链接"),
                    label(en, "Links from this document", "本文引用的其他文稿"),
                    outgoing,
                    Page::Links { outgoing: true },
                    pal,
                    cx,
                )),
            _ => return body.into_any_element(),
        };
        body = body
            .child(
                div()
                    .flex_shrink_0()
                    .child(UiTextField::new(input).small().search()),
            )
            .child(controls);
        let mut list = div()
            .id("dock-results")
            .flex()
            .flex_col()
            .gap(px(4.))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&dock.scroll);
        match &dock.result {
            None if dock.job.is_some() => {
                list = list.child(muted(label(en, "Searching…", "正在检索…").into()))
            }
            None => {
                list = list.child(muted(
                    if self.folder_root.is_some() {
                        label(
                            en,
                            "Search open documents and workspace files.",
                            "搜索已打开的文稿和工作区文件。",
                        )
                    } else {
                        label(
                            en,
                            "Search open documents. Open a folder to include more files.",
                            "搜索已打开的文稿。打开文件夹可搜索更多文件。",
                        )
                    }
                    .into(),
                ))
            }
            Some(Err(err)) => {
                list = list.child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(pal.danger))
                        .child(err.clone()),
                )
            }
            Some(Ok(results)) => {
                let summary = dock_summary(results, en);
                body = body.child(muted(summary));
                if results.hits.is_empty() && results.missing_links.is_empty() {
                    let empty = match page {
                        Page::Links { outgoing: true } if dock.filter.is_empty() => {
                            label(en, "No outgoing links.", "本文还没有本地链接。")
                        }
                        Page::Links { outgoing: false } if dock.filter.is_empty() => {
                            label(en, "No backlinks found.", "暂无其他文稿引用本文。")
                        }
                        _ => label(
                            en,
                            "No matches. Try another search.",
                            "未找到匹配项，试试其他关键词。",
                        ),
                    };
                    list = list.child(muted(empty.into()));
                }
                let mut group = "";
                for (idx, hit) in results.hits.iter().take(DOCK_ROW_LIMIT).enumerate() {
                    if let Some(name) = hit.group.as_deref() {
                        group = name;
                    }
                    let selected = idx == dock.selected;
                    let caption = format!("{}{}{}", hit.before, hit.matched, hit.after);
                    list = list.child(
                        div()
                            .id(("dock-hit", idx))
                            .w_full()
                            .flex_shrink_0()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .when(selected, |d| {
                                d.bg(pal.accent_soft_alpha(if pal.dark { 0.22 } else { 0.10 }))
                            })
                            .hover(move |s| s.bg(rgb(pal.hover)))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(12.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(pal.ink))
                                            .truncate()
                                            .child(group.to_owned()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(rgb(pal.quiet_text()))
                                            .child(format!("L{}", hit.line)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(pal.ink))
                                    .truncate()
                                    .child(caption),
                            )
                            .on_click(
                                cx.listener(move |wb, _, w, cx| wb.open_dock_hit(idx, w, cx)),
                            ),
                    );
                }
                if !results.missing_links.is_empty() {
                    let total = results.missing_links.len();
                    let title = if total > MISSING_LIMIT {
                        label(
                            en,
                            format!("Unresolved · first {MISSING_LIMIT}"),
                            format!("未创建的链接 · 前 {MISSING_LIMIT} 项"),
                        )
                    } else {
                        label(en, "Unresolved".to_owned(), "未创建的链接".to_owned())
                    };
                    list = list.child(muted(title));
                    for (i, missing) in results.missing_links.iter().take(MISSING_LIMIT).enumerate()
                    {
                        let url = missing.raw_url.clone();
                        let title = if missing.wiki {
                            format!("[[{url}]]")
                        } else {
                            url.clone()
                        };
                        list = list.child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .px(px(6.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(rgb(pal.surface))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.))
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    UiButton::new(
                                        ("dock-create-missing", i),
                                        label(en, "Create", "创建"),
                                        pal,
                                    )
                                    .scale(ButtonScale::Sm)
                                    .on_click(cx.listener(
                                        move |wb, _, _, cx| {
                                            match wb.create_missing_note_on_disk(&url, None, cx) {
                                                Ok(_) => wb.schedule_dock(false, cx),
                                                Err(err) => {
                                                    wb.show_toast(FeedbackTone::Error, err, cx)
                                                }
                                            }
                                        },
                                    )),
                                ),
                        );
                    }
                }
            }
        }
        body.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list)
                .vertical_scrollbar(&dock.scroll),
        )
        .child(
            UiButton::new(
                "dock-panel",
                label(en, "Open full panel", "打开完整面板"),
                pal,
            )
            .scale(ButtonScale::Sm)
            .tone(ButtonTone::Ghost)
            .full_width()
            .on_click(cx.listener(|wb, _, w, cx| {
                if let Some((page, query)) = wb.knowledge.dock.query(wb.knowledge.dock_tab) {
                    wb.open_knowledge_with_query(page, Some(query), w, cx);
                }
            })),
        )
        .into_any_element()
    }
}

fn dock_summary(results: &search::Results, en: bool) -> String {
    let total = results.hits.len();
    let files = results.groups;
    let mut text = if en {
        let matches = if results.limited {
            format!("{total}+ matches")
        } else {
            en_count(total, "match", "matches")
        };
        format!("{} · {matches}", en_count(files, "file", "files"))
    } else {
        let plus = if results.limited { "+" } else { "" };
        format!("{files} 篇 · {total}{plus} 处匹配")
    };
    if total > DOCK_ROW_LIMIT {
        text += &label(
            en,
            format!(" · first {DOCK_ROW_LIMIT} shown"),
            format!(" · 显示前 {DOCK_ROW_LIMIT} 处"),
        );
    }
    if results.skipped != 0 {
        text += &label(
            en,
            format!(" · {} skipped", results.skipped),
            format!(" · 跳过 {} 项", results.skipped),
        );
    }
    if results.unresolved != 0 {
        text += &label(
            en,
            format!(" · {} unresolved", results.unresolved),
            format!(" · {} 处未解析", results.unresolved),
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_between_panel_and_dock_preserves_filters_even_without_search_text() {
        let mut dock = Dock::default();
        for query in ["", "标题[0-9]+", " a "] {
            for case in [false, true] {
                for regex in [false, true] {
                    let page = Page::Search { case, regex };
                    assert_eq!(
                        dock.set_query(page.clone(), query.into()),
                        Some(SidePanelTab::Search)
                    );
                    let links = Page::Links { outgoing: true };
                    dock.set_query(links.clone(), "note.md".into());
                    dock.invalidate();
                    assert!(dock.query(SidePanelTab::Search) == Some((page, query.into())));
                    assert!(dock.query(SidePanelTab::Links) == Some((links, "note.md".into())));
                }
            }
        }
        assert!(dock.set_query(Page::Rename, String::new()).is_none());
    }

    #[test]
    fn changing_folder_or_page_retires_the_previous_scan_and_selection() {
        let mut dock = Dock {
            job: Some(Arc::new(())),
            version: Some((1, 2, true)),
            selected: 7,
            result: Some(Ok(search::Results::default())),
            ..Default::default()
        };
        let job = Arc::downgrade(dock.job.as_ref().unwrap());
        dock.invalidate();
        assert!(job.upgrade().is_none());
        assert!(dock.result.is_none() && dock.version.is_none());
        assert_eq!(dock.selected, 0);
    }

    #[test]
    fn retiring_background_drafts_drops_stale_hits_but_keeps_the_query() {
        let mut ws = Workspace {
            root: None,
            active: 1,
            en: true,
            open: (1..=4)
                .map(|id| Opened {
                    id,
                    title: format!("Draft {id}"),
                    path: None,
                    sha: None,
                    revision: 1,
                    blocked: true,
                    buffer: Some(if id == 1 { "active" } else { "background" }.into()),
                })
                .collect(),
        };
        let mut knowledge = Knowledge::default();
        let page = Page::Search {
            case: true,
            regex: false,
        };
        knowledge.dock.set_query(page.clone(), "background".into());
        for remaining in [3, 1] {
            let result = search::run(&ws, page.clone(), "background", &|| false).unwrap();
            assert_eq!(result.hits.len(), ws.open.len() - 1);
            knowledge.dock.result = Some(Ok(result));
            knowledge.dock.job = Some(Arc::new(()));
            let job = Arc::downgrade(knowledge.dock.job.as_ref().unwrap());
            ws.open.truncate(remaining);
            knowledge.invalidate_dock();
            assert!(job.upgrade().is_none());
            assert!(knowledge.dock.result.is_none());
            let (saved_page, query) = knowledge.dock.query(SidePanelTab::Search).unwrap();
            assert!(saved_page == page);
            assert_eq!(
                search::run(&ws, saved_page, &query, &|| false)
                    .unwrap()
                    .hits
                    .len(),
                remaining - 1
            );
        }
    }

    #[test]
    fn summary_explains_both_the_dock_cap_and_the_search_limit() {
        let ws = Workspace {
            root: None,
            active: 1,
            en: true,
            open: vec![Opened {
                id: 1,
                title: "Draft".into(),
                path: None,
                sha: None,
                revision: 2,
                blocked: false,
                buffer: Some("x ".repeat(1001).into()),
            }],
        };
        let mut results = search::run(
            &ws,
            Page::Search {
                case: false,
                regex: false,
            },
            "x",
            &|| false,
        )
        .unwrap();
        assert_eq!(
            dock_summary(&results, true),
            "1 file · 1000+ matches · first 80 shown"
        );
        assert!(dock_summary(&results, false).contains("1000+"));
        results.hits.truncate(1);
        results.limited = false;
        assert_eq!(dock_summary(&results, true), "1 file · 1 match");
    }
}
