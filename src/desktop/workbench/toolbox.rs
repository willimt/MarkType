//! Keep the command palette, shortcuts and the grouped tools menu in sync.

use super::tabs::{ClosedTab, Reference};
use super::*;
use crate::desktop::ui::menu::MenuNavigation;
use crate::preferences::ColumnTier;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ToolboxSubmenu {
    ColumnWidth,
    Write,
    Workspace,
    Documents,
    Export,
}

#[derive(Default)]
pub(super) struct ToolState {
    pub(super) pinned: HashSet<usize>,
    pub(super) closed: Vec<ClosedTab>,
    pub(super) reference: Option<Reference>,
    pub(super) sidebar_priority: bool,
    pub(super) reference_ticket: Option<std::sync::Arc<()>>,
    pub(super) submenu: Option<ToolboxSubmenu>,
    main_menu: Rc<MenuNavigation>,
    sub_menu: Rc<MenuNavigation>,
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
    UploadResults,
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
            (UploadResults, "上传结果", "Upload results", ""),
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

const TOOLBOX_TOP: f32 = 42.;
const TOOLBOX_MAIN_WIDTH: f32 = 278.;
const TOOLBOX_SUB_WIDTH: f32 = 286.;

fn drill_down(width: f32) -> bool {
    width < 820.
}

fn submenu_top(trigger_y: f32, height: f32) -> f32 {
    // Reserve space for the longest submenu and let the menu scroll if needed.
    (trigger_y - 6.).clamp(TOOLBOX_TOP, (height - 342.).max(TOOLBOX_TOP))
}

impl Workbench {
    pub(super) fn toolbox_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let narrow = drill_down(f32::from(w.viewport_size().width));
        let open = self.tools.submenu.is_some();
        let nav = if open {
            &self.tools.sub_menu
        } else {
            &self.tools.main_menu
        };
        let enter = if narrow { "right" } else { "left" };
        let back = if narrow { "left" } else { "right" };
        match key {
            "up" | "down" => nav.move_selection(key == "down"),
            "escape" if !open => self.close_tools(w, cx),
            _ if open && (key == back || key == "escape") => {
                self.tools.submenu = None;
                self.tools.sub_menu.reset();
            }
            _ if key == enter || matches!(key, "enter" | "return" | "space") => {
                if let Some(action) = nav.action(key == enter) {
                    w.defer(cx, move |w, c| action(w, c));
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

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
                if tool == UploadResults && !self.has_upload_results() {
                    continue;
                }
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

    fn copy_active_markdown(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let md = tab.writer.read(cx).markdown_source().to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(md));
            let msg = self.tool_text("已复制 Markdown 内容", "Copied Markdown");
            self.show_toast(FeedbackTone::Success, msg, cx);
        }
    }

    fn copy_active_path(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.path.as_deref())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(display_path(path)));
            let msg = self.tool_text("已复制文件路径", "Copied file path");
            self.show_toast(FeedbackTone::Success, msg, cx);
        }
    }

    fn build_toolbox_submenu(
        &self,
        sub: ToolboxSubmenu,
        width: f32,
        max_h: f32,
        include_back: bool,
        pal: Palette,
        cx: &Context<Self>,
    ) -> UiMenu {
        let lang = self.prefs.language;
        let active_tab = self.tabs.get(self.active_tab);
        let read_only = active_tab.is_some_and(|t| t.writer.read(cx).read_only);
        let is_pinned = self.is_pinned(self.active_tab);
        let has_closed = !self.tools.closed.is_empty();
        let has_reference = self.tools.reference.is_some();

        let ent = cx.entity();
        let tool_row = |id: &'static str,
                        zh: &'static str,
                        en: &'static str,
                        tool: Tool,
                        binding: &'static str,
                        icon_name: Option<&'static str>| {
            let ent = ent.clone();
            let mut row = UiMenuRow::new(id, self.tool_text(zh, en), pal);
            row = match icon_name {
                Some(name) => row.editor_icon(name),
                None => row.icon_spacer(),
            };
            if !binding.is_empty() {
                row = row.shortcut(format_shortcut_display(binding));
            }
            row.on_click(move |w, cx| {
                ent.update(cx, |wb, cx| wb.run_tool(tool, w, cx));
            })
        };

        let mut menu = UiMenu::new("toolbox-submenu", pal, &self.tools.sub_menu)
            .width(width)
            .max_height(max_h);
        if include_back {
            let ent_back = ent.clone();
            menu = menu
                .item(
                    UiMenuRow::new("tb-back", self.tool_text("返回", "Back"), pal)
                        .editor_icon("arrow-left")
                        .on_click(move |_, cx| {
                            ent_back.update(cx, |wb, cx| {
                                wb.tools.submenu = None;
                                cx.notify();
                            });
                        }),
                )
                .separator();
        }

        match sub {
            ToolboxSubmenu::ColumnWidth => {
                for tier in [
                    ColumnTier::Narrow,
                    ColumnTier::Standard,
                    ColumnTier::Wide,
                    ColumnTier::Full,
                ] {
                    let ent = ent.clone();
                    menu = menu.item(
                        UiMenuRow::new(("tb-col", tier as usize), tier.label(lang), pal)
                            .checked(self.prefs.column_tier == tier)
                            .on_click(move |w, cx| {
                                ent.update(cx, |wb, cx| {
                                    wb.prefs.column_tier = tier;
                                    wb.persist_prefs();
                                    wb.apply_prefs_to_tabs(cx);
                                    wb.close_tools(w, cx);
                                });
                            }),
                    );
                }
            }
            ToolboxSubmenu::Write => {
                let ent_fm = ent.clone();
                menu = menu
                    .item(tool_row(
                        "tb-w-template",
                        "从模板新建",
                        "New from template",
                        Template,
                        "ctrl-shift-n",
                        Some("file"),
                    ))
                    .item(tool_row(
                        "tb-w-snippet",
                        "文本片段",
                        "Snippets",
                        Snippet,
                        "ctrl-alt-j",
                        None,
                    ))
                    .item(tool_row(
                        "tb-w-typeset",
                        "中英文排版",
                        "CJK typography",
                        Typeset,
                        "",
                        Some("wand"),
                    ))
                    .item(tool_row(
                        "tb-w-table",
                        "表格与排序",
                        "Table and sort",
                        Table,
                        "",
                        Some("table"),
                    ))
                    .item(
                        tool_row("tb-w-paste", "智能粘贴", "Smart paste", Paste, "", None)
                            .checked(self.prefs.smart_paste),
                    )
                    .item(tool_row(
                        "tb-w-stats",
                        "写作统计",
                        "Writing statistics",
                        Stats,
                        "",
                        None,
                    ))
                    .separator()
                    .item(
                        UiMenuRow::new(
                            "tb-w-frontmatter",
                            self.tool_text("添加文档属性", "Add Frontmatter"),
                            pal,
                        )
                        .icon_spacer()
                        .disabled(read_only)
                        .on_click(move |w, cx| {
                            ent_fm.update(cx, |wb, cx| {
                                wb.close_tools(w, cx);
                                if let Some(tab) = wb.tabs.get(wb.active_tab) {
                                    tab.writer.update(cx, |v, cx| v.insert_frontmatter(w, cx));
                                }
                            });
                        }),
                    );
            }
            ToolboxSubmenu::Workspace => {
                menu = menu
                    .item(tool_row(
                        "tb-ws-search",
                        "工作区全文搜索",
                        "Search in files",
                        Search,
                        "ctrl-shift-f",
                        Some("search"),
                    ))
                    .item(tool_row(
                        "tb-ws-links",
                        "链接与反向引用",
                        "Links and backlinks",
                        Links,
                        "",
                        Some("link"),
                    ))
                    .item(tool_row(
                        "tb-ws-rename",
                        "重命名并更新引用",
                        "Rename and update links",
                        Rename,
                        "",
                        Some("edit"),
                    ))
                    .separator()
                    .item(tool_row(
                        "tb-ws-back",
                        "返回上一位置",
                        "Go back",
                        Back,
                        "ctrl-alt-left",
                        Some("arrow-left"),
                    ))
                    .item(tool_row(
                        "tb-ws-forward",
                        "前往下一位置",
                        "Go forward",
                        Forward,
                        "ctrl-alt-right",
                        Some("arrow-right"),
                    ));
            }
            ToolboxSubmenu::Documents => {
                menu = menu
                    .item(tool_row(
                        "tb-d-history",
                        "本地版本历史",
                        "Local history",
                        History,
                        "ctrl-alt-h",
                        Some("history"),
                    ))
                    .item(
                        tool_row(
                            "tb-d-compare",
                            "双栏对照",
                            "Compare side by side",
                            Compare,
                            "",
                            Some("panel-right"),
                        )
                        .checked(has_reference),
                    )
                    .separator()
                    .item(
                        tool_row(
                            "tb-d-pin",
                            if is_pinned {
                                "取消固定当前标签"
                            } else {
                                "固定当前标签"
                            },
                            if is_pinned { "Unpin tab" } else { "Pin tab" },
                            Pin,
                            "",
                            Some("pin"),
                        )
                        .checked(is_pinned),
                    )
                    .item(
                        tool_row(
                            "tb-d-reopen",
                            "重新打开关闭的标签",
                            "Reopen closed tab",
                            Reopen,
                            "ctrl-shift-t",
                            None,
                        )
                        .disabled(!has_closed),
                    )
                    .item(tool_row(
                        "tb-d-close-clean",
                        "关闭已保存的标签",
                        "Close saved tabs",
                        CloseClean,
                        "",
                        None,
                    ));
            }
            ToolboxSubmenu::Export => {
                let ent_pdf = ent.clone();
                let ent_html = ent.clone();
                menu = menu
                    .item(
                        UiMenuRow::new(
                            "tb-e-pdf",
                            self.tool_text("导出 PDF (Typst)", "Export PDF (Typst)"),
                            pal,
                        )
                        .editor_icon("export")
                        .shortcut(self.format_shortcut_hint("export_typst"))
                        .on_click(move |w, cx| {
                            ent_pdf.update(cx, |wb, cx| {
                                wb.tools.submenu = None;
                                wb.open_export_dialog(ExportFormat::TypstPdf, cx);
                                wb.sync_export_inputs(w, cx);
                            });
                        }),
                    )
                    .item(
                        UiMenuRow::new(
                            "tb-e-html",
                            self.tool_text("导出 HTML", "Export HTML"),
                            pal,
                        )
                        .icon_spacer()
                        .shortcut(self.format_shortcut_hint("export_html"))
                        .on_click(move |w, cx| {
                            ent_html.update(cx, |wb, cx| {
                                wb.tools.submenu = None;
                                wb.open_export_dialog(ExportFormat::Html, cx);
                                wb.sync_export_inputs(w, cx);
                            });
                        }),
                    )
                    .separator()
                    .item(tool_row(
                        "tb-e-images",
                        "图片管理",
                        "Manage images",
                        Images,
                        "ctrl-alt-i",
                        Some("image"),
                    ))
                    .item(
                        tool_row(
                            "tb-e-upload-results",
                            "上传结果",
                            "Upload results",
                            UploadResults,
                            "",
                            None,
                        )
                        .disabled(!self.has_upload_results()),
                    )
                    .item(tool_row(
                        "tb-e-preflight",
                        "发布前检查",
                        "Preflight checks",
                        Preflight,
                        "",
                        Some("check"),
                    ))
                    .item(tool_row(
                        "tb-e-merge",
                        "合并导出 PDF",
                        "Merge to PDF",
                        Merge,
                        "",
                        None,
                    ))
                    .item(tool_row(
                        "tb-e-bundle",
                        "打包 Markdown 与图片",
                        "Bundle Markdown and images",
                        Bundle,
                        "",
                        None,
                    ));
            }
        }
        menu
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_toolbox(
        &self,
        active_mode: ViewMode,
        wide_canvas: bool,
        toc_visible: bool,
        vp_w: f32,
        vp_h: f32,
        pal: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let ent = cx.entity();
        let max_h = (vp_h - 60.0).max(240.0);
        let active_sub = self.tools.submenu;
        let has_path = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.path.as_ref())
            .is_some();
        let has_reference = self.tools.reference.is_some();
        let narrow = drill_down(vp_w);

        let clear_hover = |ent: &Entity<Self>| {
            let ent = ent.clone();
            move |hovered: &bool, _: &mut Window, cx: &mut App| {
                if *hovered {
                    ent.update(cx, |wb, cx| {
                        if wb.tools.submenu.take().is_some() {
                            cx.notify();
                        }
                    });
                }
            }
        };
        let sub_row = |id: &'static str,
                       zh: &'static str,
                       en: &'static str,
                       sub: ToolboxSubmenu,
                       icon_name: Option<&'static str>| {
            let ent_h = ent.clone();
            let ent_c = ent.clone();
            let mut row = UiMenuRow::new(id, self.tool_text(zh, en), pal);
            row = match icon_name {
                Some(name) => row.editor_icon(name),
                None => row.icon_spacer(),
            };
            row.submenu(!narrow)
                .active(active_sub == Some(sub))
                .on_hover(move |hovered, _, cx| {
                    if *hovered && !narrow {
                        ent_h.update(cx, |wb, cx| {
                            if wb.tools.submenu != Some(sub) {
                                wb.tools.sub_menu.reset();
                                wb.tools.submenu = Some(sub);
                                cx.notify();
                            }
                        });
                    }
                })
                .on_click(move |_, cx| {
                    ent_c.update(cx, |wb, cx| {
                        // A click after hover keeps the same submenu open.
                        if wb.tools.submenu != Some(sub) {
                            wb.tools.sub_menu.reset();
                        }
                        wb.tools.submenu = Some(sub);
                        cx.notify();
                    });
                })
        };

        let backdrop = div()
            .id("toolbox-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, _, w, cx| {
                    wb.close_tools(w, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, _, w, cx| {
                    wb.close_tools(w, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|wb, _, w, cx| {
                    wb.close_tools(w, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll(cx.listener(|wb, _, w, cx| {
                wb.close_tools(w, cx);
            }));

        if narrow && let Some(sub) = active_sub {
            let drilled = self.build_toolbox_submenu(sub, TOOLBOX_SUB_WIDTH, max_h, true, pal, cx);
            return backdrop.child(
                div()
                    .absolute()
                    .top(px(42.0))
                    .right(px(12.0))
                    .child(drilled),
            );
        }

        let main_menu = UiMenu::new("toolbox-menu", pal, &self.tools.main_menu)
            .width(TOOLBOX_MAIN_WIDTH)
            .max_height(max_h)
            .item(
                UiMenuRow::new(
                    "tb-compare",
                    self.tool_text("双栏对照", "Compare side by side"),
                    pal,
                )
                .editor_icon("panel-right")
                .checked(has_reference)
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| ent.update(cx, |wb, cx| wb.run_tool(Tool::Compare, w, cx))
                }),
            )
            .item(sub_row(
                "tb-col-width",
                "正文宽度",
                "Column Width",
                ToolboxSubmenu::ColumnWidth,
                None,
            ))
            .separator()
            .item(
                UiMenuRow::new("tb-source", self.tool_text("源码模式", "Source Mode"), pal)
                    .editor_icon("code")
                    .shortcut(self.format_shortcut_hint("toggle_source"))
                    .checked(active_mode == ViewMode::Source)
                    .on_hover(clear_hover(&ent))
                    .on_click({
                        let ent = ent.clone();
                        move |w, cx| {
                            ent.update(cx, |wb, cx| {
                                let next = if active_mode == ViewMode::Source {
                                    ViewMode::LivePreview
                                } else {
                                    ViewMode::Source
                                };
                                wb.close_tools(w, cx);
                                wb.toggle_view_mode(next, cx);
                            });
                        }
                    }),
            )
            .item(
                UiMenuRow::new(
                    "tb-hide-syntax",
                    self.tool_text("隐藏 Markdown 语法标记", "Hide Markdown Syntax"),
                    pal,
                )
                .icon_spacer()
                .checked(self.prefs.hide_syntax_markers)
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.toggle_hide_syntax_markers_pref(cx);
                            wb.close_tools(w, cx);
                        });
                    }
                }),
            )
            .item(
                UiMenuRow::new("tb-zen", self.tool_text("专注模式", "Zen Mode"), pal)
                    .editor_icon("focus")
                    .shortcut(format_shortcut_display("f11"))
                    .checked(self.zen_mode)
                    .on_hover(clear_hover(&ent))
                    .on_click({
                        let ent = ent.clone();
                        move |w, cx| {
                            ent.update(cx, |wb, cx| {
                                wb.close_tools(w, cx);
                                wb.toggle_zen_mode(cx);
                            });
                        }
                    }),
            )
            .item(
                UiMenuRow::new(
                    "tb-para-focus",
                    self.tool_text("段落聚焦", "Paragraph Focus"),
                    pal,
                )
                .icon_spacer()
                .shortcut(self.format_shortcut_hint("paragraph_focus"))
                .checked(self.prefs.paragraph_focus)
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.toggle_paragraph_focus_pref(cx);
                            wb.close_tools(w, cx);
                        });
                    }
                }),
            )
            .item(
                UiMenuRow::new(
                    "tb-typewriter",
                    self.tool_text("打字机模式", "Typewriter Mode"),
                    pal,
                )
                .icon_spacer()
                .shortcut(self.format_shortcut_hint("typewriter"))
                .checked(self.prefs.typewriter)
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.toggle_typewriter_pref(cx);
                            wb.close_tools(w, cx);
                        });
                    }
                }),
            )
            .item(
                UiMenuRow::new(
                    "tb-reading",
                    self.tool_text("只读模式", "Reading Mode"),
                    pal,
                )
                .editor_icon("read")
                .shortcut(format_shortcut_display("ctrl-shift-r"))
                .checked(active_mode == ViewMode::Reading)
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.close_tools(w, cx);
                            wb.toggle_reading_mode(cx);
                        });
                    }
                }),
            )
            .separator()
            .item(
                UiMenuRow::new(
                    "tb-find",
                    self.tool_text("查找与替换", "Find & Replace"),
                    pal,
                )
                .icon(IconName::Search)
                .shortcut(self.format_shortcut_hint("find_replace"))
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.close_tools(w, cx);
                            wb.open_find(false, w, cx);
                        });
                    }
                }),
            )
            .item(
                UiMenuRow::new("tb-toc", self.tool_text("显示大纲", "Show Outline"), pal)
                    .editor_icon("outline")
                    .shortcut(format_shortcut_display("ctrl-shift-l"))
                    .checked(toc_visible)
                    .on_hover(clear_hover(&ent))
                    .on_click({
                        let ent = ent.clone();
                        move |w, cx| {
                            ent.update(cx, |wb, cx| {
                                wb.close_tools(w, cx);
                                wb.toggle_toc(wide_canvas, cx);
                            });
                        }
                    }),
            )
            .item(
                UiMenuRow::new("tb-status", self.tool_text("状态栏", "Status Bar"), pal)
                    .icon_spacer()
                    .checked(self.prefs.show_status_bar)
                    .on_hover(clear_hover(&ent))
                    .on_click({
                        let ent = ent.clone();
                        move |w, cx| {
                            ent.update(cx, |wb, cx| {
                                wb.toggle_status_bar_pref(cx);
                                wb.close_tools(w, cx);
                            });
                        }
                    }),
            )
            .item(
                UiMenuRow::new(
                    "tb-code-wrap",
                    self.tool_text("代码块自动换行", "Wrap Code Lines"),
                    pal,
                )
                .editor_icon("wrap-text")
                .checked(self.prefs.code_wrap)
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    let next = !self.prefs.code_wrap;
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.set_code_wrap_pref(next, cx);
                            wb.close_tools(w, cx);
                        });
                    }
                }),
            )
            .separator()
            .item(sub_row(
                "tb-grp-write",
                "写作工具",
                "Writing Tools",
                ToolboxSubmenu::Write,
                Some("sparkles"),
            ))
            .item(sub_row(
                "tb-grp-workspace",
                "工作区与导航",
                "Workspace & Navigation",
                ToolboxSubmenu::Workspace,
                Some("folder"),
            ))
            .item(sub_row(
                "tb-grp-docs",
                "文稿与标签",
                "Documents & Tabs",
                ToolboxSubmenu::Documents,
                Some("history"),
            ))
            .separator()
            .item(sub_row(
                "tb-grp-export",
                "导出与发布",
                "Export & Publish",
                ToolboxSubmenu::Export,
                Some("export"),
            ))
            .item(
                UiMenuRow::new(
                    "tb-copy-md",
                    self.tool_text("复制为 Markdown", "Copy as Markdown"),
                    pal,
                )
                .editor_icon("copy")
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.copy_active_markdown(cx);
                            wb.close_tools(w, cx);
                        });
                    }
                }),
            )
            .item(
                UiMenuRow::new(
                    "tb-copy-path",
                    self.tool_text("复制文件路径", "Copy File Path"),
                    pal,
                )
                .icon_spacer()
                .disabled(!has_path)
                .on_hover(clear_hover(&ent))
                .on_click({
                    let ent = ent.clone();
                    move |w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.copy_active_path(cx);
                            wb.close_tools(w, cx);
                        });
                    }
                }),
            )
            .separator()
            .item(
                UiMenuRow::new("tb-settings", self.tool_text("设置…", "Settings…"), pal)
                    .icon(IconName::Settings)
                    .shortcut(self.format_shortcut_hint("settings"))
                    .on_hover(clear_hover(&ent))
                    .on_click({
                        let ent = ent.clone();
                        move |_, cx| {
                            ent.update(cx, |wb, cx| {
                                wb.tools.submenu = None;
                                wb.open_general_settings();
                                cx.notify();
                            });
                        }
                    }),
            );

        let mut container = backdrop.child(
            div()
                .absolute()
                .top(px(42.0))
                .right(px(12.0))
                .child(main_menu),
        );
        if let Some(sub) = active_sub {
            let y = self.tools.main_menu.trigger_y().unwrap_or(TOOLBOX_TOP);
            let sub_top = submenu_top(y, vp_h);
            let submenu = self.build_toolbox_submenu(
                sub,
                TOOLBOX_SUB_WIDTH,
                vp_h - sub_top - 12.,
                false,
                pal,
                cx,
            );
            container = container.child(
                div()
                    .absolute()
                    .top(px(sub_top))
                    .right(px(12. + TOOLBOX_MAIN_WIDTH))
                    .child(submenu),
            );
        }
        container
    }

    pub(super) fn close_tools(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.tools.submenu = None;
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
        if tool == Hub && self.overlay == OverlayKind::Toolbox {
            self.close_tools(w, cx);
            return;
        }
        self.tools.submenu = None;
        self.overlay = OverlayKind::None;
        self.pending_open = None;
        self.focus_tab(self.active_tab, w, cx);
        match tool {
            Hub => {
                self.tools.main_menu.reset();
                self.tools.sub_menu.reset();
                self.overlay = OverlayKind::Toolbox;
            }
            Search => self.open_workspace_search(w, cx),
            Back | Forward => self.navigate_history(tool == Forward, w, cx),
            Rename => self.open_rename(w, cx),
            Links => self.open_backlinks(w, cx),
            Images => self.open_image_tools(w, cx),
            UploadResults => self.open_upload_results(cx),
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
    fn submenu_uses_trigger_bounds_and_stays_inside_the_window() {
        assert!(drill_down(760.));
        assert!(!drill_down(1220.));
        assert_eq!(submenu_top(148., 800.), 142.);
        assert_eq!(submenu_top(-120., 520.), TOOLBOX_TOP);
        assert!(submenu_top(780., 800.) + 330. <= 788.);
    }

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
