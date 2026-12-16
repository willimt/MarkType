//! Keep the command palette, shortcuts and the grouped tools menu in sync.

use super::tabs::{ClosedTab, Reference};
use super::*;
use crate::desktop::ui::ButtonScale;

#[derive(Default)]
pub(super) struct ToolState {
    pub(super) pinned: HashSet<usize>,
    pub(super) closed: Vec<ClosedTab>,
    pub(super) reference: Option<Reference>,
    pub(super) reference_ticket: Option<std::sync::Arc<()>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tool {
    Hub,
    Search,
    Back,
    Forward,
    Links,
    Rename,
    Template,
    Snippet,
    Stats,
    Typeset,
    Table,
    Paste,
    History,
    Compare,
    Pin,
    Reopen,
    CloseClean,
    Images,
    Preflight,
    Merge,
    Bundle,
}

use Tool::*;

struct Group(
    &'static str,
    &'static str,
    &'static [(Tool, &'static str, &'static str, &'static str)],
);

const GROUPS: &[Group] = &[
    Group(
        "写作",
        "Write",
        &[
            (Template, "从模板新建", "New from template", "ctrl-shift-n"),
            (Snippet, "文本片段", "Snippets", "ctrl-alt-j"),
            (Typeset, "中英文排版", "CJK typography", ""),
            (Table, "表格与排序", "Table and sort", ""),
            (Paste, "智能粘贴", "Smart paste", ""),
            (Stats, "写作统计", "Writing statistics", ""),
        ],
    ),
    Group(
        "工作区",
        "Workspace",
        &[
            (Search, "工作区全文搜索", "Search in files", "ctrl-shift-f"),
            (Links, "链接与反向引用", "Links and backlinks", ""),
            (Rename, "重命名并更新引用", "Rename and update links", ""),
            (Back, "返回上一位置", "Go back", "ctrl-alt-left"),
            (Forward, "前往下一位置", "Go forward", "ctrl-alt-right"),
        ],
    ),
    Group(
        "文稿与标签",
        "Documents and tabs",
        &[
            (History, "本地版本历史", "Local history", "ctrl-alt-h"),
            (Compare, "双栏对照", "Compare side by side", ""),
            (Pin, "固定或取消固定", "Toggle pinned tab", ""),
            (
                Reopen,
                "重新打开关闭的标签",
                "Reopen closed tab",
                "ctrl-shift-t",
            ),
            (CloseClean, "关闭已保存的标签", "Close saved tabs", ""),
        ],
    ),
    Group(
        "资源与发布",
        "Images and publishing",
        &[
            (Images, "图片管理", "Manage images", "ctrl-alt-i"),
            (Preflight, "发布前检查", "Preflight checks", ""),
            (Merge, "合并导出 PDF", "Merge to PDF", ""),
            (
                Bundle,
                "打包 Markdown 与图片",
                "Bundle Markdown and images",
                "",
            ),
        ],
    ),
];

impl Workbench {
    pub(super) fn tool_text(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.prefs.language.is_english() {
            en
        } else {
            zh
        }
    }

    pub(super) fn append_tools(&self, rows: &mut Vec<(String, String, UiCb)>, cx: &Context<Self>) {
        for group in GROUPS {
            for &(tool, zh, en, binding) in group.2 {
                let host = cx.entity();
                let hint = if binding.is_empty() {
                    self.tool_text(group.0, group.1).to_owned()
                } else {
                    format_shortcut_display(binding)
                };
                rows.push((
                    self.tool_text(zh, en).to_owned(),
                    hint,
                    Rc::new(move |w, c| host.update(c, |wb, c| wb.run_tool(tool, w, c))),
                ));
            }
        }
    }

    pub(super) fn render_toolbox(&self, pal: Palette, cx: &Context<Self>) -> UiDialog {
        let host = cx.entity();
        let mut dlg = UiDialog::new("tools", self.tool_text("写作工具", "Writing tools"), pal)
            .width(720.)
            .on_dismiss(move |w, c| host.update(c, |wb, c| wb.close_tools(w, c)));
        for group in GROUPS {
            let mut buttons = div().w_full().flex().flex_wrap().gap(px(6.));
            for &(tool, zh, en, binding) in group.2 {
                buttons = buttons.child(
                    UiButton::new(("tool", tool as usize), self.tool_text(zh, en), pal)
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Secondary)
                        .when(!binding.is_empty(), |b| {
                            b.tooltip(format_shortcut_display(binding))
                        })
                        .on_click(cx.listener(move |wb, _, w, c| wb.run_tool(tool, w, c))),
                );
            }
            dlg = dlg.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(pal.accent))
                            .child(self.tool_text(group.0, group.1)),
                    )
                    .child(buttons),
            );
        }
        dlg.footer_action(
            UiButton::new("done", self.tool_text("关闭", "Close"), pal)
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(|wb, _, w, c| wb.close_tools(w, c))),
        )
    }

    pub(super) fn close_tools(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.overlay = OverlayKind::None;
        self.focus_tab(self.active_tab, w, cx);
        cx.notify();
    }

    pub(super) fn run_tool(&mut self, tool: Tool, w: &mut Window, cx: &mut Context<Self>) {
        if self.save_prompt_open
            || (Self::is_blocking_overlay(&self.overlay)
                && !matches!(
                    self.overlay,
                    OverlayKind::CommandPalette | OverlayKind::Toolbox
                ))
        {
            return;
        }
        self.overlay = OverlayKind::None;
        self.pending_open = None;
        self.focus_tab(self.active_tab, w, cx);
        match tool {
            Hub => self.overlay = OverlayKind::Toolbox,
            Search => self.open_workspace_search(w, cx),
            Back | Forward => self.navigate_history(tool == Forward, w, cx),
            Rename => self.open_rename(w, cx),
            Links => self.open_backlinks(w, cx),
            Images => self.open_image_tools(w, cx),
            Preflight => self.open_preflight(w, cx),
            Merge => self.open_merge_pdf(w, cx),
            Bundle => self.open_bundle(w, cx),
            Compare => self.open_reference(w, cx),
            Pin => self.toggle_pinned(self.active_tab, w, cx),
            Reopen => self.reopen_closed(w, cx),
            CloseClean => self.close_clean_tabs(w, cx),
            History => self.open_revisions(w, cx),
            Template | Snippet | Stats | Table | Typeset | Paste => self.open_writing(tool, w, cx),
        }
        cx.notify();
    }

    /// Apply one command to one editor. Async callers check the document
    /// identity and source revision again before entering this method.
    pub(super) fn apply_tool_edit(
        &mut self,
        markdown: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return false;
        };
        tab.writer.update(cx, |v, c| {
            if v.read_only
                || v.prose.preedit().is_some()
                || v.editor.marked_range().is_some()
                || v.markdown_source() == markdown
            {
                return false;
            }
            v.replace_document_markdown(&markdown, window, c);
            v.reveal = false;
            v.markdown_source() == markdown
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_names_and_shortcuts_are_unique() {
        let mut zh = HashSet::new();
        let mut en = HashSet::new();
        let mut keys = HashSet::new();
        for group in GROUPS {
            for &(_, a, b, key) in group.2 {
                assert!(zh.insert(a) && en.insert(b));
                if !key.is_empty() {
                    assert!(keys.insert(key));
                }
            }
        }
    }
}
