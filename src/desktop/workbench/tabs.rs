//! Pinned tabs, a bounded list of paths to reopen, and independent reading panes.
use super::*;
use crate::desktop::ui::ButtonScale;

const CLOSED_LIMIT: usize = 24;

pub(super) struct ClosedTab {
    path: PathBuf,
    mode: ViewMode,
    cursor: usize,
    scroll: f32,
}

impl ClosedTab {
    pub(super) fn to_entry(&self) -> crate::session::ClosedTabEntry {
        crate::session::ClosedTabEntry {
            path: self.path.clone(),
            view_mode: match self.mode {
                ViewMode::Source => "source".into(),
                ViewMode::Reading => "reading".into(),
                ViewMode::LivePreview => "live".into(),
            },
            cursor: self.cursor,
            scroll_bits: self.scroll.to_bits(),
        }
    }

    pub(super) fn from_entry(entry: crate::session::ClosedTabEntry) -> Self {
        let mode = match entry.view_mode.as_str() {
            "source" => ViewMode::Source,
            "reading" => ViewMode::Reading,
            _ => ViewMode::LivePreview,
        };
        let raw_scroll = f32::from_bits(entry.scroll_bits);
        Self {
            path: entry.path,
            mode,
            cursor: entry.cursor,
            scroll: if raw_scroll.is_finite() {
                raw_scroll.min(0.0)
            } else {
                0.0
            },
        }
    }
}

pub(super) struct Reference {
    id: usize,
    pub(super) writer: Entity<Writer>,
    sync_scroll: bool,
    last_synced_ratio: Option<f32>,
    sync_ticket: Option<std::sync::Arc<()>>,
    _subscription: Subscription,
    _source_subscription: Subscription,
}

fn keep_closed(stack: &mut Vec<ClosedTab>, item: ClosedTab) {
    stack.retain(|other| !same_workspace_path(&other.path, &item.path));
    stack.push(item);
    if stack.len() > CLOSED_LIMIT {
        stack.remove(0);
    }
}

impl Workbench {
    pub(super) fn is_pinned(&self, idx: usize) -> bool {
        self.tabs
            .get(idx)
            .is_some_and(|t| self.tools.pinned.contains(&t.id))
    }
    pub(super) fn toggle_pinned(&mut self, idx: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let id = tab.id;
        if !self.tools.pinned.remove(&id) {
            self.tools.pinned.insert(id);
        }
        self.place_pinned_tabs_first();
        self.dirty_since.get_or_insert_with(Instant::now);
        self.close_tools(w, cx);
    }

    pub(super) fn place_pinned_tabs_first(&mut self) {
        let Some(active) = self.tabs.get(self.active_tab).map(|t| t.id) else {
            return;
        };
        self.tabs
            .sort_by_key(|t| !self.tools.pinned.contains(&t.id));
        self.active_tab = self.tab_index(active).unwrap_or_default();
        self.tab_scroll.scroll_to_item(self.active_tab);
    }

    pub(super) fn remove_tab(&mut self, idx: usize, cx: &App) {
        self.observe_counts(false, cx);
        let tab = self.tabs.remove(idx);
        // A search snapshot includes background drafts. Even if the active
        // tab stays the same, discard both their snippets and any pending scan.
        self.knowledge.invalidate_dock();
        self.tools.pinned.remove(&tab.id);
        if self
            .tools
            .reference
            .as_ref()
            .is_some_and(|r| r.id == tab.id)
        {
            self.tools.reference = None;
        }
        // Never retain the discarded contents of a dirty document in this list.
        if let Some(path) = tab.path {
            let v = tab.writer.read(cx);
            keep_closed(
                &mut self.tools.closed,
                ClosedTab {
                    path,
                    mode: v.view_mode(),
                    cursor: v.active_outline_pos(),
                    scroll: v.scroll_offset_y(),
                },
            );
        }
    }

    pub(super) fn rename_closed_paths(&mut self, old: &Path, new: &Path) {
        for t in &mut self.tools.closed {
            if same_workspace_path(&t.path, old) {
                t.path = new.to_owned();
            }
        }
    }

    pub(super) fn remove_closed_path(&mut self, path: &Path) {
        self.tools
            .closed
            .retain(|t| !same_workspace_path(&t.path, path));
    }

    pub(super) fn reopen_closed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        while let Some(t) = self.tools.closed.pop() {
            // A file may already have been reopened from the sidebar or a workspace.
            if self.tabs.iter().any(|tab| {
                tab.path
                    .as_deref()
                    .is_some_and(|p| same_workspace_path(p, &t.path))
            }) {
                continue;
            }
            if let Err(e) =
                self.open_file_in_batch(&t.path, t.mode == ViewMode::Reading, true, w, cx)
            {
                if t.path.is_file() {
                    self.tools.closed.push(t);
                }
                self.show_toast(FeedbackTone::Warning, e, cx);
                return;
            }
            let active = &self.tabs[self.active_tab];
            if active
                .path
                .as_deref()
                .is_some_and(|p| same_workspace_path(p, &t.path))
            {
                active.writer.update(cx, |v, c| {
                    if t.mode == ViewMode::Source {
                        v.set_view_mode(ViewMode::Source, w, c);
                    }
                    v.restore_viewport_cx(t.cursor, t.scroll.to_bits(), c);
                });
            }
            return;
        }
        self.show_toast(
            FeedbackTone::Info,
            self.tool_text("没有可重新打开的文件", "No recently closed files"),
            cx,
        );
    }

    pub(super) fn tab_context_menu(
        &self,
        id: usize,
        pal: Palette,
        cx: &Context<Self>,
    ) -> Option<UiMenu> {
        let idx = self.tab_index(id)?;
        let lang = self.prefs.language;
        let label = if self.is_pinned(idx) {
            self.tool_text("取消固定", "Unpin tab")
        } else {
            self.tool_text("固定标签", "Pin tab")
        };
        // A pending open can replace a tab between rendering the menu and clicking.
        let action = |run: fn(&mut Self, usize, &mut Window, &mut Context<Self>)| {
            let host = cx.entity();
            move |w: &mut Window, c: &mut App| {
                host.update(c, |wb, cx| {
                    if !matches!(wb.overlay, OverlayKind::TabContextMenu {tab_id, ..} if tab_id == id) {
                        return;
                    }
                    wb.overlay = OverlayKind::None;
                    cx.notify();
                    if let Some(index) = wb.tab_index(id) {
                        run(wb, index, w, cx);
                    }
                });
            }
        };
        let mut menu = UiMenu::new("tab-ctx-menu", pal, &self.popup_menu)
            .width(288.)
            .item(UiMenuRow::new("tc-pin", label, pal).on_click(action(Self::toggle_pinned)))
            .item(
                UiMenuRow::new(
                    "tc-reference",
                    self.tool_text("在右侧对照", "Read on the right"),
                    pal,
                )
                .on_click(action(Self::set_reference)),
            )
            .item(
                UiMenuRow::new(
                    "tc-reopen",
                    self.tool_text("重新打开关闭的标签", "Reopen closed tab"),
                    pal,
                )
                .shortcut(format_shortcut_display("ctrl-shift-t"))
                .on_click(action(|wb, _, w, c| wb.run_tool(Tool::Reopen, w, c))),
            )
            .separator()
            .item(
                UiMenuRow::new("tc-save", tr(lang, "menu.save_doc"), pal)
                    .on_click(action(|wb, i, w, c| wb.save_tab_at(i, false, w, c))),
            );
        if self.tabs[idx].path.is_some() {
            menu = menu
                .item(
                    UiMenuRow::new("tc-copy", tr(lang, "tabs.copy_path"), pal).on_click(action(
                        |wb, i, _, c| {
                            if let Some(path) = &wb.tabs[i].path {
                                c.write_to_clipboard(ClipboardItem::new_string(display_path(path)));
                                let msg = wb.tool_text("已复制文件路径", "Copied file path");
                                wb.show_toast(FeedbackTone::Success, msg, c);
                            }
                        },
                    )),
                )
                .item(
                    UiMenuRow::new("tc-reveal", tr(lang, "tabs.show_in_folder"), pal).on_click(
                        action(|wb, i, _, c| {
                            if let Some(path) = &wb.tabs[i].path {
                                c.reveal_path(&system_open_path(path));
                            }
                        }),
                    ),
                )
                .item(
                    UiMenuRow::new("tc-reload", tr(lang, "dialogs.reload_disk"), pal).on_click(
                        action(|wb, i, _, c| {
                            wb.reload_tab_from_disk(i, c);
                        }),
                    ),
                );
        }
        menu = menu.separator().item(
            UiMenuRow::new("tc-close", tr(lang, "tabs.close_tab"), pal)
                .on_click(action(Self::close_tab_request)),
        );
        if self.tabs.len() > 1 {
            menu = menu.item(
                UiMenuRow::new("tc-close-other", tr(lang, "tabs.close_other_tabs"), pal)
                    .on_click(action(Self::close_other_tabs)),
            );
        }
        if idx + 1 < self.tabs.len() {
            menu = menu.item(
                UiMenuRow::new("tc-close-right", tr(lang, "tabs.close_tabs_right"), pal)
                    .on_click(action(Self::close_tabs_right)),
            );
        }
        Some(
            menu.item(
                UiMenuRow::new("tc-close-clean", tr(lang, "tabs.close_clean_tabs"), pal)
                    .on_click(action(|wb, _, w, c| wb.close_clean_tabs(w, c))),
            ),
        )
    }
    pub(super) fn open_reference(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() < 2 {
            self.show_toast(
                FeedbackTone::Info,
                self.tool_text("请先打开另一篇文稿", "Open a second document to compare"),
                cx,
            );
            return;
        }
        self.overlay = OverlayKind::ChooseReference;
        w.focus(&self.wb_focus, cx);
        cx.notify();
    }

    pub(super) fn render_reference_picker(&self, pal: Palette, cx: &Context<Self>) -> UiDialog {
        let ent = cx.entity();
        let mut dialog = UiDialog::new(
            "reference-picker",
            self.tool_text("选择右侧参考文稿", "Choose a reference"),
            pal,
        )
        .width(550.)
        .on_dismiss(move |w, c| ent.update(c, |wb, c| wb.close_tools(w, c)));
        for (i, label) in self.tab_display_labels().into_iter().enumerate() {
            if i == self.active_tab {
                continue;
            }
            let id = self.tabs[i].id;
            dialog = dialog.child(
                UiButton::new(("ref-tab", id), label, pal)
                    .full_width()
                    .on_click(cx.listener(move |wb, _, w, c| {
                        if let Some(i) = wb.tab_index(id) {
                            wb.set_reference(i, w, c);
                        }
                    })),
            );
        }
        if self.tools.reference.is_some() {
            dialog = dialog.footer_action(self.close_reference_button(pal, cx));
        }
        dialog
    }

    fn close_reference_button(&self, pal: Palette, cx: &Context<Self>) -> UiButton {
        UiButton::new("close-ref", self.tool_text("结束对照", "Close split"), pal)
            .scale(ButtonScale::Sm)
            .tone(ButtonTone::Ghost)
            .on_click(cx.listener(|wb, _, w, c| {
                wb.tools.reference = None;
                wb.tools.reference_ticket = None;
                wb.close_tools(w, c);
            }))
    }

    pub(super) fn set_reference(&mut self, idx: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.close_tools(w, cx);
        self.tools.sidebar_priority = false;
        self.load_reference(idx, None, false, w, cx);
    }

    fn load_reference(
        &mut self,
        idx: usize,
        preserve_scroll: Option<f32>,
        preserve_sync_scroll: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.len() < 2 || idx >= self.tabs.len() {
            self.open_reference(w, cx);
            return;
        }
        if idx == self.active_tab {
            self.switch_to_tab(if idx > 0 { idx - 1 } else { 1 }, w, cx);
        }
        let tab = &self.tabs[idx];
        let id = tab.id;
        let text = tab.writer.read(cx).markdown_source().to_owned();
        let ticket = std::sync::Arc::new(());
        self.tools.reference_ticket = Some(ticket.clone());
        cx.spawn_in(w, async move |host, cx| {
            let doc = cx
                .background_executor()
                .spawn(async move { PreparedDocument::new(text) })
                .await;
            let _ = cx.update(|window, cx| {
                let _ = host.update(cx, |wb, c| {
                    if !wb
                        .tools
                        .reference_ticket
                        .as_ref()
                        .is_some_and(|current| std::sync::Arc::ptr_eq(current, &ticket))
                    {
                        return;
                    }
                    wb.tools.reference_ticket = None;
                    let Some(idx) = wb.tab_index(id) else {
                        return;
                    };
                    let src = wb.tabs[idx].writer.clone();
                    let pal = wb.current_palette(window);
                    let writer = c.new(|c| {
                        let mut v = Writer::from_document(doc, pal, c);
                        let main = src.read(c);
                        v.base_dir = main.base_dir.clone();
                        v.draft_images_dir = main.draft_images_dir.clone();
                        v.draft_assets.clone_from(&main.draft_assets);
                        v.image_cache = main.image_cache.clone();
                        v.load_remote_images = main.load_remote_images;
                        v.prose_font = main.prose_font;
                        v.prose_font_family.clone_from(&main.prose_font_family);
                        v.code_font_family.clone_from(&main.code_font_family);
                        v.prose_size = main.prose_size;
                        v.code_size = main.code_size;
                        v.code_wrap = main.code_wrap;
                        v.line_height_ratio = main.line_height_ratio;
                        v.set_english(main.english);
                        v.set_view_mode_cx(ViewMode::Reading, c);
                        if let Some(y) = preserve_scroll {
                            v.set_scroll_offset_y(y);
                        }
                        v
                    });
                    let sub =
                        c.subscribe_in(
                            &writer,
                            window,
                            |wb, _, ev: &Changed, window, c| match ev {
                                Changed::Lightbox(content) => {
                                    wb.image_tools.reset_lightbox();
                                    wb.overlay = OverlayKind::Lightbox(content.clone());
                                    c.notify();
                                }
                                Changed::OpenTarget(target) => {
                                    if let Some(i) =
                                        wb.tools.reference.as_ref().and_then(|r| wb.tab_index(r.id))
                                    {
                                        let id = wb.tabs[i].writer.entity_id();
                                        let wiki = wb.tools.reference.as_ref().is_some_and(|r| {
                                            let doc = &r.writer.read(c).prose;
                                            doc.wikilink_at(doc.selection().head()).as_deref()
                                                == Some(target)
                                        });
                                        if !wiki || !wb.follow_wiki_link(target, id, window, c) {
                                            wb.handle_open_target(target, id, window, c);
                                        }
                                    }
                                }
                                Changed::EnterWriteMode => {
                                    if let Some(i) =
                                        wb.tools.reference.as_ref().and_then(|r| wb.tab_index(r.id))
                                    {
                                        wb.switch_to_tab(i, window, c);
                                    }
                                }
                                Changed::SetCodeWrap(wrap) => {
                                    wb.set_code_wrap_pref(*wrap, c);
                                }
                                _ => {}
                            },
                        );
                    let source_sub = c.subscribe_in(&src, window, |wb, _, ev: &Changed, w, c| {
                        if matches!(ev, Changed::Text) {
                            wb.schedule_reference_sync(w, c);
                        }
                    });
                    wb.tools.reference = Some(Reference {
                        id,
                        writer,
                        sync_scroll: preserve_sync_scroll,
                        last_synced_ratio: None,
                        sync_ticket: None,
                        _subscription: sub,
                        _source_subscription: source_sub,
                    });
                    c.notify();
                });
            });
        })
        .detach();
    }

    fn schedule_reference_sync(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(reference) = &mut self.tools.reference else {
            return;
        };
        let id = reference.id;
        let ticket = std::sync::Arc::new(());
        reference.sync_ticket = Some(ticket.clone());
        cx.spawn_in(w, async move |host, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let _ = cx.update(|window, cx| {
                let _ = host.update(cx, |wb, c| {
                    let Some(r) = &wb.tools.reference else {
                        return;
                    };
                    if r.id != id
                        || !r
                            .sync_ticket
                            .as_ref()
                            .is_some_and(|cur| std::sync::Arc::ptr_eq(cur, &ticket))
                    {
                        return;
                    }
                    let prev_scroll = r.writer.read(c).scroll_offset_y();
                    let sync_scroll = r.sync_scroll;
                    if let Some(i) = wb.tab_index(id) {
                        wb.load_reference(i, Some(prev_scroll), sync_scroll, window, c);
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn sync_reference_scroll(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.tools.reference else {
            return;
        };
        if !r.sync_scroll || self.tab_index(r.id).is_none_or(|i| i == self.active_tab) {
            return;
        }
        let Some(active) = self.tabs.get(self.active_tab) else {
            return;
        };
        let ratio = active.writer.read(cx).scroll_progress();
        if r.last_synced_ratio
            .is_some_and(|prev| (prev - ratio).abs() < 0.002)
        {
            return;
        }
        let view = r.writer.clone();
        if let Some(r) = &mut self.tools.reference {
            r.last_synced_ratio = Some(ratio);
        }
        view.update(cx, |v, c| {
            v.set_scroll_progress(ratio);
            c.notify();
        });
    }

    // On small displays make room for an explicitly requested comparison.
    // Closing it restores the sidebar without ever changing the preference.
    // Explicitly reopening the sidebar gives it priority until the next comparison.
    pub(super) fn sidebar_visible(&self, width: f32) -> bool {
        if self.zen_mode || !self.sidebar_open {
            return false;
        }
        let inset = clamp_sidebar_width(self.prefs.sidebar_width, width) + PANEL_DIVIDER_WIDTH;
        self.tools.sidebar_priority
            || self.reference_width(width) == 0.
            || self.reference_width(width - inset) > 0.
    }

    pub(super) fn reference_width(&self, available: f32) -> f32 {
        if available >= 600.
            && self
                .tools
                .reference
                .as_ref()
                .is_some_and(|r| self.tab_index(r.id).is_some_and(|i| i != self.active_tab))
        {
            let ratio = self.prefs.reference_ratio.clamp(0.25, 0.70);
            let max_w = (available - 320.0).max(260.0);
            (available * ratio).floor().clamp(260.0, max_w)
        } else {
            0.
        }
    }

    pub(super) fn render_reference(
        &self,
        width: f32,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let r = self.tools.reference.as_ref()?;
        let id = r.id;
        let i = self.tab_index(id)?;
        let view = r.writer.clone();
        let viewport = WriterViewport::new(width - 1., 0., 0.);
        if view.read(cx).viewport != viewport
            || view.read(cx).palette.paper != pal.paper
            || view.read(cx).load_remote_images != self.prefs.allow_remote_images
        {
            view.update(cx, |v, c| {
                v.viewport = viewport;
                v.palette = pal;
                v.load_remote_images = self.prefs.allow_remote_images;
                c.notify();
            });
        }
        let title = format!(
            "{} · {}",
            self.tool_text("参考", "Reference"),
            self.tabs[i].title
        );
        let sync_active = r.sync_scroll;
        let header = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .h(px(37.))
            .flex_shrink_0()
            .bg(rgb(pal.rail()))
            .text_size(px(12.))
            .text_color(rgb(pal.muted))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(
                UiButton::new(
                    "sync-reference-scroll",
                    self.tool_text("同步滚动", "Sync scroll"),
                    pal,
                )
                .scale(ButtonScale::Sm)
                .tone(if sync_active {
                    ButtonTone::Primary
                } else {
                    ButtonTone::Ghost
                })
                .on_click(cx.listener(|wb, _, _, cx| {
                    if let Some(r) = &mut wb.tools.reference {
                        r.sync_scroll = !r.sync_scroll;
                        r.last_synced_ratio = None;
                    }
                    wb.sync_reference_scroll(cx);
                    cx.notify();
                })),
            )
            .child(
                UiButton::new("refresh-reference", self.tool_text("刷新", "Refresh"), pal)
                    .scale(ButtonScale::Sm)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(move |wb, _, w, c| {
                        if let Some(i) = wb.tab_index(id) {
                            let prev_scroll = wb
                                .tools
                                .reference
                                .as_ref()
                                .map(|r| r.writer.read(c).scroll_offset_y());
                            let sync = wb.tools.reference.as_ref().is_some_and(|r| r.sync_scroll);
                            wb.load_reference(i, prev_scroll, sync, w, c);
                        }
                    })),
            )
            .child(self.close_reference_button(pal, cx));
        Some(
            div()
                .w(px(width))
                .h_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .child(header)
                .child(div().flex_1().min_h_0().child(view))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reopening_is_bounded_and_favors_last_closed_occurrence() {
        let mut stack = Vec::new();
        for i in 0..50 {
            keep_closed(
                &mut stack,
                ClosedTab {
                    path: format!("{i}.md").into(),
                    mode: ViewMode::Reading,
                    cursor: i,
                    scroll: 0.,
                },
            );
        }
        keep_closed(
            &mut stack,
            ClosedTab {
                path: "42.md".into(),
                mode: ViewMode::Source,
                cursor: 10,
                scroll: -120.,
            },
        );
        assert_eq!(stack.len(), CLOSED_LIMIT);
        assert_eq!(
            stack
                .iter()
                .filter(|t| t.path == Path::new("42.md"))
                .count(),
            1
        );
        assert_eq!(stack.pop().unwrap().cursor, 10);
    }
}
