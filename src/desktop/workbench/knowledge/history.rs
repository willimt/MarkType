//! Back and forward are committed only after the destination opens. A pending
//! file read may be cancelled by a later click or a workspace change.

use super::*;
use search::Stamp;
use std::collections::VecDeque;

const HISTORY_LIMIT: usize = 100;

#[derive(Clone, Debug)]
pub(in crate::desktop::workbench) struct Location {
    id: usize,
    path: Option<PathBuf>,
    mode: ViewMode,
    anchor: usize,
    cursor: usize,
    scroll_y: f32,
    reveal: bool,
}

impl Location {
    fn same(&self, other: &Self) -> bool {
        let same_doc = self.id == other.id
            || self
                .path
                .as_deref()
                .zip(other.path.as_deref())
                .is_some_and(|(a, b)| links::key(a) == links::key(b));
        same_doc
            && self.mode == other.mode
            && self.anchor == other.anchor
            && self.cursor == other.cursor
            && (self.scroll_y - other.scroll_y).abs() < 1.0
    }
}

#[derive(Clone)]
pub(in crate::desktop::workbench) enum Landing {
    Normal,
    Heading(Option<String>),
    Text(Range<usize>, Stamp),
    Restore { forward: bool, target: Location },
}

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
    moving: bool,
}

impl History {
    fn stack(&mut self, forward: bool) -> &mut VecDeque<Location> {
        if forward {
            &mut self.forward
        } else {
            &mut self.back
        }
    }

    fn push(&mut self, forward: bool, start: Location) {
        let stack = self.stack(forward);
        if stack.back().is_some_and(|last| last.same(&start)) {
            return;
        }
        if stack.len() == HISTORY_LIMIT {
            stack.pop_front();
        }
        stack.push_back(start);
    }

    fn remember(&mut self, start: Location) {
        if !self.moving {
            self.forward.clear();
            self.push(false, start);
        }
    }

    pub(super) fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub(super) fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    fn finish(&mut self, forward: bool, target: &Location, start: Option<Location>) {
        let stack = self.stack(forward);
        if stack.back().is_some_and(|last| last.same(target)) {
            stack.pop_back();
            if let Some(start) = start {
                self.push(!forward, start);
            }
        }
    }

    pub(super) fn renamed(&mut self, old: &Path, new: &Path) {
        for item in self.back.iter_mut().chain(&mut self.forward) {
            if item
                .path
                .as_deref()
                .is_some_and(|p| links::key(p) == links::key(old))
            {
                item.path = Some(new.to_owned());
            }
        }
    }
}

impl Knowledge {
    pub(in crate::desktop::workbench) fn can_navigate_back(&self) -> bool {
        self.history.can_back()
    }

    pub(in crate::desktop::workbench) fn can_navigate_forward(&self) -> bool {
        self.history.can_forward()
    }
}

/// Map the matched source bytes through the visible projection to an exact
/// UTF-16 position. Do not select a nearby but unrelated duplicate if a
/// Markdown destination or formatting marker has no visible counterpart.
fn visual_range(
    editor: &crate::mv_core::editing::Editor,
    prose: &crate::prose_engine::ProseEngine,
    source: Range<usize>,
) -> Option<Range<usize>> {
    let projection = editor.projection();
    let visible = projection.text();
    let needle = editor.document.source().get(source.clone())?;
    let start = projection.visible_offset(source.start).ok()?;
    let end = projection.visible_offset(source.end).ok()?;
    if visible.get(start..end)? != needle {
        return None;
    }
    let mut cursor = 0;
    let mut result = None;
    prose.for_each_visual_text(None, &mut |run, pos| {
        if cursor > start || result.is_some() {
            return;
        }
        let Some(gap) = visible[cursor..].find(run) else {
            cursor = visible.len() + 1;
            return;
        };
        let left = cursor + gap;
        cursor = left + run.len();
        if left <= start && end <= cursor {
            let a = pos + run[..start - left].encode_utf16().count();
            result = Some(a..a + needle.encode_utf16().count());
        }
    });
    result
}

impl Workbench {
    fn location(&self, cx: &App) -> Option<Location> {
        let tab = self.tabs.get(self.active_tab)?;
        let writer = tab.writer.read(cx);
        let (anchor, cursor) = if writer.uses_prose_canvas() {
            let sel = writer.prose.selection();
            (sel.anchor(), sel.head())
        } else {
            let sel = writer.editor.document.selection();
            (sel.anchor, sel.head)
        };
        Some(Location {
            id: tab.id,
            path: tab.path.clone(),
            mode: writer.view_mode(),
            anchor,
            cursor,
            scroll_y: writer.scroll_offset_y(),
            reveal: writer.scroll_anim.is_some() || writer.reveal,
        })
    }

    pub(in crate::desktop::workbench) fn remember_location(&mut self, cx: &App) {
        if !self.knowledge.history.moving
            && let Some(start) = self.location(cx)
        {
            self.knowledge.history.remember(start);
        }
    }

    pub(in crate::desktop::workbench) fn navigate_history(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.knowledge.is_committing() || self.save_prompt_open {
            return;
        }
        self.pending_open = None;
        let current = self.location(cx);
        while let Some(target) = self.knowledge.history.stack(forward).back().cloned() {
            let tab = self.tab_index(target.id);
            if current.as_ref().is_some_and(|now| now.same(&target))
                || (tab.is_none() && target.path.is_none())
            {
                self.knowledge.history.stack(forward).pop_back();
                continue;
            }
            let path = target.path.clone();
            let landing = Landing::Restore { forward, target };
            if let Some(idx) = tab {
                self.land_in_tab(idx, landing, window, cx);
            } else if let Some(path) = path {
                self.open_selected_at(path, landing, window, cx);
            }
            return;
        }
        let en = self.prefs.language.is_english();
        let message = if forward {
            label(en, "No next location", "没有下一处位置")
        } else {
            label(en, "No previous location", "没有上一处位置")
        };
        self.show_toast(FeedbackTone::Info, message, cx);
    }

    pub(in crate::desktop::workbench) fn reject_landing(&mut self, landing: &Landing) {
        if let Landing::Restore { forward, target } = landing {
            self.knowledge.history.finish(*forward, target, None);
        }
    }

    pub(in crate::desktop::workbench) fn land_in_tab(
        &mut self,
        idx: usize,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate_to(landing, window, cx, |wb, window, cx| {
            wb.switch_to_tab(idx, window, cx);
            Ok(())
        });
    }

    pub(in crate::desktop::workbench) fn navigate_to(
        &mut self,
        landing: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
        go: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> Result<(), String>,
    ) {
        let start = self.location(cx);
        self.knowledge.history.moving = true;
        let result = go(self, window, cx);
        self.knowledge.history.moving = false;
        if let Err(err) = result {
            self.show_toast(FeedbackTone::Error, err, cx);
            return;
        }
        let tab = &self.tabs[self.active_tab];
        let writer = tab.writer.clone();
        let en = self.prefs.language.is_english();
        match landing {
            Landing::Restore { forward, target } => {
                self.knowledge.history.finish(forward, &target, start);
                writer.update(cx, |w, cx| {
                    if w.view_mode() != target.mode {
                        w.set_view_mode(target.mode, window, cx);
                    }
                    w.scroll_anim = None;
                    w.jump_to_top = false;
                    w.restore_viewport_cx(target.cursor, target.scroll_y.to_bits(), cx);
                    if target.anchor != target.cursor && w.view_mode() == target.mode {
                        if w.uses_prose_canvas() {
                            w.prose.set_text_selection(target.anchor, target.cursor);
                        } else {
                            let _ = w
                                .editor
                                .document
                                .select(crate::mv_core::document::Selection {
                                    anchor: target.anchor,
                                    head: target.cursor,
                                });
                        }
                    }
                    // If the user pressed Back while a heading was still
                    // scrolling into view, Forward must reveal that heading.
                    w.reveal = target.reveal;
                    cx.emit(Changed::Selection);
                });
                return;
            }
            Landing::Text(range, stamp) => {
                let current = match stamp {
                    Stamp::Buffer(id, rev) => {
                        tab.id == id && writer.read(cx).editor.document.revision() == rev
                    }
                    Stamp::Disk(sha) => {
                        !tab.is_dirty(cx)
                            && tab
                                .file
                                .as_ref()
                                .is_some_and(|file| file.sha256_hex.as_str() == sha.as_ref())
                    }
                };
                if current
                    && writer
                        .read(cx)
                        .markdown_source()
                        .get(range.clone())
                        .is_some()
                {
                    let found = writer.update(cx, |w, cx| {
                        w.scroll_anim = None;
                        if w.uses_prose_canvas() {
                            if let Some(visual) = visual_range(&w.editor, &w.prose, range.clone()) {
                                w.select_visual_match_cx(visual, cx);
                                return true;
                            }
                            if w.read_only {
                                if let Some(caret) =
                                    visual_range(&w.editor, &w.prose, range.start..range.start)
                                {
                                    w.select_visual_match_cx(caret, cx);
                                }
                                return false;
                            }
                            w.set_view_mode(ViewMode::Source, window, cx);
                        }
                        w.select_source_highlight(Some(range), cx);
                        true
                    });
                    if !found {
                        self.show_toast(
                            FeedbackTone::Info,
                            label(
                                en,
                                "This match is only visible in source mode.",
                                "该匹配仅在源码模式可见。",
                            ),
                            cx,
                        );
                    }
                } else {
                    self.show_toast(
                        FeedbackTone::Warning,
                        label(
                            en,
                            "The document changed. Search again to locate the match.",
                            "文稿已更改，请重新搜索以定位匹配。",
                        ),
                        cx,
                    );
                }
            }
            Landing::Heading(Some(fragment)) => {
                let headings = writer.read(cx).cached_headings();
                if let Some(pos) =
                    crate::mv_core::markdown::resolve_heading_anchor(&headings, &fragment)
                {
                    writer.update(cx, |w, cx| w.jump_to_outline_pos(pos, window, cx));
                } else {
                    self.show_toast(
                        FeedbackTone::Warning,
                        label(
                            en,
                            format!("Heading not found: {fragment}"),
                            format!("未找到标题“{fragment}”"),
                        ),
                        cx,
                    );
                }
            }
            Landing::Normal | Landing::Heading(None) => {}
        }
        if let Some(start) = start
            && self.location(cx).is_none_or(|end| !end.same(&start))
        {
            self.knowledge.history.remember(start);
        }
    }

    pub(in crate::desktop::workbench) fn follow_workspace_link(
        &mut self,
        target: &str,
        writer_id: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let wiki = self
            .tabs
            .iter()
            .find(|t| t.writer.entity_id() == writer_id)
            .is_some_and(|tab| {
                let prose = &tab.writer.read(cx).prose;
                prose.wikilink_at(prose.selection().head()).as_deref() == Some(target)
            });
        if wiki {
            self.follow_wiki_link(target, writer_id, window, cx)
        } else {
            self.follow_indexed_link(target, writer_id, false, window, cx)
        }
    }

    pub(in crate::desktop::workbench) fn follow_wiki_link(
        &mut self,
        target: &str,
        writer_id: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.follow_indexed_link(target, writer_id, true, window, cx)
    }

    fn follow_indexed_link(
        &mut self,
        target: &str,
        writer_id: gpui_kit::EntityId,
        wiki: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !links::local_target(target) {
            return false;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.writer.entity_id() == writer_id)
        else {
            return false;
        };
        if let Some(fragment) = target.strip_prefix('#') {
            self.land_in_tab(
                index,
                Landing::Heading(Some(fragment.to_owned())),
                window,
                cx,
            );
            return true;
        }
        if let Some(id) = target.strip_prefix('^') {
            let writer = self.tabs[index].writer.clone();
            if let Some(pos) = writer.read(cx).prose.find_footnote_definition(id) {
                self.remember_location(cx);
                self.switch_to_tab(index, window, cx);
                writer.update(cx, |w, cx| w.jump_to_outline_pos(pos, window, cx));
            }
            return true;
        }
        let mut catalog =
            links::Catalog::for_link(self.folder_root.as_deref(), &self.folder_entries, target);
        for path in self.tabs.iter().filter_map(|t| t.path.as_deref()) {
            catalog.add(path);
        }
        let from = self.tabs[index].path.as_deref();
        let (_, fragment) = local_link_target(target);
        let Some(path) = catalog.resolve(from, target, wiki) else {
            if wiki {
                let candidates = catalog.ambiguous_candidates(from, target, true);
                if candidates.len() > 1 {
                    self.open_ambiguous_links(
                        target,
                        fragment.map(str::to_owned),
                        candidates,
                        window,
                        cx,
                    );
                    return true;
                }
            }
            // The caller still handles URLs, directories, external files and
            // direct relative paths outside the mounted workspace.
            return false;
        };
        self.open_selected_at(
            path.to_owned(),
            Landing::Heading(fragment.map(str::to_owned)),
            window,
            cx,
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(id: usize, cursor: usize) -> Location {
        Location {
            id,
            path: Some(format!("{id}.md").into()),
            anchor: cursor,
            cursor,
            mode: ViewMode::Source,
            scroll_y: 0.0,
            reveal: false,
        }
    }

    #[test]
    fn only_successful_navigation_moves_the_opposite_stack() {
        let mut history = History::default();
        history.remember(at(1, 20));
        history.remember(at(1, 20));
        history.remember(at(1, 300));
        assert_eq!(history.back.len(), 2);
        history.finish(false, &at(2, 20), Some(at(1, 500)));
        assert!(history.forward.is_empty());
        history.finish(false, &at(1, 300), Some(at(2, 500)));
        history.finish(false, &at(1, 20), Some(at(1, 300)));
        assert_eq!(history.forward.back().unwrap().cursor, 300);
        history.finish(true, &at(1, 300), Some(at(1, 20)));
        assert_eq!(history.forward.back().unwrap().id, 2);
        history.remember(at(1, 301));
        assert!(history.forward.is_empty());
    }

    #[test]
    fn history_is_bounded_and_rename_tracks_both_directions() {
        let mut history = History::default();
        for i in 0..150 {
            history.remember(at(1, i));
        }
        assert_eq!(history.back.len(), HISTORY_LIMIT);
        history.finish(false, &at(1, 149), Some(at(1, 152)));
        history.renamed(Path::new("1.md"), Path::new("new.md"));
        assert!(
            history
                .back
                .iter()
                .chain(&history.forward)
                .all(|p| p.path.as_deref() == Some(Path::new("new.md")))
        );
    }

    #[test]
    fn search_reaches_the_correct_utf16_position_in_duplicate_paragraphs() {
        let text = "开头\n\n相同🙂文本\n\n相同🙂文本\n";
        let editor = crate::mv_core::editing::Editor::new(text);
        let mut prose = crate::prose_engine::ProseEngine::from_markdown(text);
        let first = text.find("🙂").unwrap();
        let last = text.rfind("🙂").unwrap();
        let a = visual_range(&editor, &prose, first..first + 4).unwrap();
        let b = visual_range(&editor, &prose, last..last + 4).unwrap();
        assert_eq!(b.len(), 2);
        assert!(a.end < b.start);
        assert!(prose.set_text_selection(b.start, b.end));
        assert_eq!(prose.selected_text(), "🙂");
    }

    #[test]
    fn hidden_markdown_destination_never_selects_unrelated_visible_text() {
        let text = "[label](target.md)\n\ntarget.md\n";
        let editor = crate::mv_core::editing::Editor::new(text);
        let prose = crate::prose_engine::ProseEngine::from_markdown(text);
        let hidden = text.find("target.md").unwrap();
        assert!(visual_range(&editor, &prose, hidden..hidden + 9).is_none());
    }
}
