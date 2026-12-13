//! Main MarkType desktop workbench: TitleBar, conditional tab strip, sidebar,
//! canvas, find/replace, command palette, export & settings modals, recovery, and dialogs.

use crate::desktop::assets::icon;
use crate::desktop::controls::IconButton;
use crate::desktop::export_dialog::{ExportDialogState, ExportFormat, render_export_dialog};
use crate::desktop::find_bar::{FindState, render_find_bar};
use crate::desktop::highlight;
use crate::desktop::math_preview::{rasterize_math_png, render_math_lightbox_body};
use crate::desktop::media::{ImagePayload, MediaFormat, RemoteImageCache, is_image_path};
use crate::desktop::mermaid_preview::{
    rasterize_mermaid_png, render_mermaid_lightbox, render_mermaid_svg,
};
use crate::desktop::navigation::{OpenTabSummary, SidebarCallbacks, SidebarProps, render_sidebar};
use crate::desktop::recovery::RecoveryCoordinator;
use crate::desktop::settings_view::{
    FontSettingsMeta, SettingsDialogCallbacks, SettingsDialogProps, SettingsDirTarget, SettingsTab,
    render_settings_dialog,
};
use crate::desktop::theme::{
    CODE_FONT_CANDIDATES, PROSE_FONT_CANDIDATES, Palette, ProseFontPreset, THEME_FAMILIES,
    UI_FONT_CANDIDATES, custom_themes_dir, font_is_installed, installed_fonts,
    invalidate_custom_theme_cache, list_custom_themes, mix_rgb, resolve_code_font, resolve_palette,
    resolve_prose_font, resolve_ui_font, suggested_fonts,
};
use crate::desktop::ui::{
    ButtonTone, FeedbackTone, UiButton, UiCb, UiDialog, UiInlineNotice, UiKbd, UiMenu, UiMenuRow,
    UiTextField, UiToast,
};
use crate::desktop::writer::{Changed, LightboxContent, Writer};
use crate::export::html::{HtmlExportOptions, export_to_html};
use crate::export::typst::{
    TypstExportRequest, default_metadata_for_doc,
    frontmatter::parse_frontmatter,
    run_typst_export,
    templates::{list_templates, user_templates_dir},
};
use crate::i18n::{tr, tr_count, tr_name};
use crate::mv_core::document::DocumentStats;
use crate::preferences::{
    AppearanceMode, CUSTOMIZABLE_SHORTCUTS, LineEndingPref, Preferences, format_shortcut_display,
    load_preferences, save_preferences,
};
use crate::projection::ViewMode;
use crate::search::{compile_pattern, find_matches, next_match_index};
use crate::session::{RecoveryDoc, RecoveryJournal, default_app_data_dir, load_recovery_journal};
use crate::storage::{
    FileSnapshot, FolderEntry, StorageError, display_path, read_markdown_file, save_as_new_file,
    save_image_asset, save_markdown_guarded, scan_workspace_folder, unsaved_assets_base_dir,
    write_atomic_file,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Sizable, TitleBar};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, ClipboardItem, Context, Div, Entity, ExternalPaths, FocusHandle,
    Focusable, FontWeight, Image, ImageFormat, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, PathPromptOptions, Pixels, Point, Render,
    ScrollEvent, ScrollHandle, StatefulInteractiveElement, Styled, StyledImage, Subscription,
    Window, div, point, px, rgb, transparent_black,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const WELCOME_SAMPLE: &str = r#"---
title: "MarkType — 落笔如诗，排版成章"
subtitle: "原生 Rust · GPUI 即时渲染 · Typst 出版级导出"
author: "MarkType"
---

# 欢迎使用 MarkType

**MarkType** 是一款面向长文写作与技术出版的本地优先原生 Markdown 编辑器。默认采用 **Live Preview（即时渲染）**：光标离开时呈现精致排版，光标所在行自动展开源码标记，按 `Ctrl+Shift+M` 可随时切换纯源码视图。

> [!TIP]
> 在空行输入 `/` 可唤起双栏斜杠菜单；选中文字后可点击浮动格式条或输入 `*`、`~`、`` ` ``、`=` 一键包裹；按 `Ctrl+Shift+P` 或点击右上角导出按钮即可生成 Typst 出版级 PDF。

## 核心特性概览

| 模块 | 快捷键 | 能力说明 |
| :--- | :---: | :--- |
| 全局命令面板 | `Ctrl+P` | 切文档、跳大纲、切换视图与导出 |
| 侧边栏（大纲/文件） | `Ctrl+\` | 实时标题大纲与工作区文件树 |
| 查找与替换 | `Ctrl+F` / `Ctrl+H` | 正则表达式（支持 `$1`）、选区范围与一步撤销 |
| 段落聚焦 / 打字机 | `F8` / `F9` | 专注当前段落或光标居中写作 |

## 数学公式与 Mermaid 图表

行内公式 $E = mc^2$ 与原生 2D 排版块级公式：

$$
\sum_{i=1}^{n} \frac{x_i^2}{\sqrt{n}} = \alpha + \beta
$$

```mermaid
flowchart LR
  A[Markdown 写作] --> B{导出选择}
  B -->|出版级文档| C[Typst PDF]
  B -->|离线分享| D[单文件 HTML]
```

## 待办与代码块

- [x] 纯 Rust + GPUI 原生绘制，单文件启动无 WebView 负担
- [x] 完整支持 Windows 中文输入法（IME）与剪贴板截图粘贴
- [ ] 在这里写下你的第一篇技术文章或论文笔记

```rust
fn main() {
    println!("Write clearly in Markdown, publish cleanly with Typst.");
}
```
"#;

const MAX_OPEN_TABS: usize = 100;

/// Compute disambiguated display labels for open tabs: unique filenames stay
/// concise, while duplicate filenames append ` — <parent_dir>`.
pub(crate) fn compute_tab_display_labels(items: &[(String, Option<&Path>)]) -> Vec<String> {
    use std::collections::HashMap;
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (title, _) in items {
        *counts.entry(title.to_ascii_lowercase()).or_insert(0) += 1;
    }
    items
        .iter()
        .map(|(title, path)| {
            if counts
                .get(&title.to_ascii_lowercase())
                .copied()
                .unwrap_or(0)
                > 1
                && let Some(parent) = path
                    .and_then(|p| p.parent())
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
            {
                format!("{title} — {parent}")
            } else {
                title.clone()
            }
        })
        .collect()
}

/// Compute the active heading index in `headings` for byte/UTF-16 position `pos`.
pub(crate) fn resolve_active_toc_heading(
    headings: &[(usize, u8, String)],
    pos: usize,
) -> Option<usize> {
    headings.iter().rposition(|(h_pos, _, _)| *h_pos <= pos)
}

/// Dismiss the innermost active overlay / popover on Escape; returns `true` if handled.
pub(crate) fn step_escape_overlay(
    overlay: &mut OverlayKind,
    recording_shortcut: &mut Option<String>,
    open_font_picker: &mut Option<usize>,
) -> bool {
    if matches!(overlay, OverlayKind::Settings(SettingsTab::Shortcuts))
        && recording_shortcut.is_some()
    {
        *recording_shortcut = None;
        return true;
    }
    if matches!(overlay, OverlayKind::Settings(_)) && open_font_picker.is_some() {
        *open_font_picker = None;
        return true;
    }
    if *overlay != OverlayKind::None {
        *overlay = OverlayKind::None;
        *recording_shortcut = None;
        *open_font_picker = None;
        return true;
    }
    false
}

pub(crate) struct NewTabArgs {
    pub title: String,
    pub path: Option<PathBuf>,
    pub file: Option<FileSnapshot>,
    pub saved_sha256: Option<String>,
    pub force_crlf: bool,
    pub content: String,
    pub mode: ViewMode,
    pub recovered: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingClose {
    Tab(usize),
}

pub(crate) struct TabState {
    pub id: usize,
    pub title: String,
    pub path: Option<PathBuf>,
    pub file: Option<FileSnapshot>,
    pub saved: Arc<str>,
    pub conflict: bool,
    pub recovered: bool,
    pub is_initial_welcome: bool,
    pub writer: Entity<Writer>,
    _sub: Subscription,
}

impl TabState {
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.recovered || self.writer.read(cx).markdown_source() != self.saved.as_ref()
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum OverlayKind {
    None,
    FileMenu,
    TabListMenu,
    TabContextMenu {
        tab_idx: usize,
        anchor: Point<Pixels>,
    },
    EditorContextMenu(Point<Pixels>),
    CommandPalette,
    ShortcutsHelp,
    Settings(SettingsTab),
    Export,
    LinkDialog,
    Lightbox(LightboxContent),
    CloseConfirm {
        tab_idx: usize,
    },
    ExitConfirm,
    ConflictDialog {
        tab_idx: usize,
    },
}

pub struct Workbench {
    preview: bool,
    app_data_dir: PathBuf,
    prefs: Preferences,
    tabs: Vec<TabState>,
    active_tab: usize,
    next_tab_id: usize,
    hovered_tab: Option<usize>,
    sidebar_open: bool,
    sidebar_open_docs_expanded: bool,
    sidebar_folder_expanded: bool,
    sidebar_recent_expanded: bool,
    toc_pinned: bool,
    toc_narrow_open: bool,
    toc_hover: bool,
    toc_collapsed: HashSet<usize>,
    folder_root: Option<PathBuf>,
    folder_entries: Vec<FolderEntry>,
    recent_paths: Vec<PathBuf>,
    overlay: OverlayKind,
    wb_focus: FocusHandle,
    modal_was_open: bool,
    modal_was_palette: bool,
    modal_was_settings: bool,
    cached_custom_themes: Vec<(String, String, Palette)>,
    cached_custom_themes_dark: Option<bool>,
    force_quit_confirmed: bool,
    close_after_save: Option<PendingClose>,
    export_inputs_dirty: bool,
    last_theme: Option<(String, bool, u8, String, String)>,
    cmd_palette_selected: usize,
    cmd_palette_scroll: ScrollHandle,
    toast: Option<(FeedbackTone, String, u64)>,
    toast_seq: u64,
    find: FindState,
    export: ExportDialogState,
    recording_shortcut_id: Option<String>,
    shortcut_notice: Option<(FeedbackTone, String)>,
    open_font_picker: Option<usize>,
    dirty_since: Option<Instant>,
    last_checkpoint_at: Instant,
    recovery: Arc<RecoveryCoordinator>,
    image_cache: RemoteImageCache,
    // Inputs & scroll handles
    sidebar_filter_input: Entity<InputState>,
    find_query_input: Entity<InputState>,
    find_replace_input: Entity<InputState>,
    cmd_palette_input: Entity<InputState>,
    exp_title_input: Entity<InputState>,
    exp_subtitle_input: Entity<InputState>,
    exp_author_input: Entity<InputState>,
    exp_date_input: Entity<InputState>,
    font_search_input: Entity<InputState>,
    set_assets_input: Entity<InputState>,
    link_input: Entity<InputState>,
    link_input_needs_focus: bool,
    sidebar_scroll: ScrollHandle,
    toc_scroll: ScrollHandle,
    tab_scroll: ScrollHandle,
    settings_scroll: ScrollHandle,
    font_picker_scroll: ScrollHandle,
    localized_subs: Vec<Subscription>,
    _subs: Vec<Subscription>,
}

impl Workbench {
    pub fn new(
        preview: bool,
        initial_paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let app_data_dir = default_app_data_dir();
        let prefs = if preview {
            Preferences::default()
        } else {
            load_preferences(&app_data_dir)
        };
        crate::i18n::set_language(prefs.language);
        crate::desktop::editor_i18n::set_english(prefs.language.is_english());
        let palette = resolve_palette(
            &prefs.theme_family,
            prefs.appearance,
            window,
            (!preview).then_some(app_data_dir.as_path()),
        );
        palette.apply_with_typography(
            f32::from(prefs.ui_scale),
            &prefs.ui_font,
            &prefs.code_font,
            cx,
        );
        super::apply_custom_shortcuts(&prefs.shortcuts, cx);

        let recovery = Arc::new(RecoveryCoordinator::start(app_data_dir.clone(), preview));
        let image_cache = RemoteImageCache::new(prefs.allow_remote_images);

        let sidebar_filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(prefs.language, "sidebar.filter_placeholder"))
        });
        let find_query_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(prefs.language, "find.find_placeholder"))
        });
        let find_replace_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(prefs.language, "find.replace_placeholder"))
        });
        let cmd_palette_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if prefs.language.is_english() {
                "Search commands, tabs, or headings..."
            } else {
                "输入命令、文件名或标题..."
            })
        });
        let exp_title_input = cx.new(|cx| InputState::new(window, cx));
        let exp_subtitle_input = cx.new(|cx| InputState::new(window, cx));
        let exp_author_input = cx.new(|cx| InputState::new(window, cx));
        let exp_date_input = cx.new(|cx| InputState::new(window, cx));
        let font_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if prefs.language.is_english() {
                "Search system fonts..."
            } else {
                "搜索系统字体..."
            })
        });
        let set_assets_input =
            cx.new(|cx| InputState::new(window, cx).default_value(prefs.assets_subdir.clone()));
        let link_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if prefs.language.is_english() {
                "https://example.com or #heading"
            } else {
                "https://example.com 或 #标题锚点"
            })
        });

        let subs = vec![
            cx.subscribe(&set_assets_input, |this, state, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = state.read(cx).value().to_string();
                    this.prefs.assets_subdir = if val.trim().is_empty() {
                        "assets".into()
                    } else {
                        val
                    };
                    this.persist_prefs();
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &link_input,
                window,
                |this, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. })
                        && matches!(this.overlay, OverlayKind::LinkDialog)
                    {
                        let url = this.link_input.read(cx).value().to_string();
                        this.overlay = OverlayKind::None;
                        if let Some(t) = this.tabs.get(this.active_tab) {
                            t.writer
                                .update(cx, |v, cx| v.apply_link_href(&url, window, cx));
                        }
                        cx.notify();
                    }
                },
            ),
        ];

        let toc_auto_open = prefs.toc_auto_open;
        let wb_focus = cx.focus_handle();
        let initial_theme_key = (
            prefs.theme_family.clone(),
            palette.dark,
            prefs.ui_scale,
            prefs.ui_font.clone(),
            prefs.code_font.clone(),
        );
        let mut wb = Self {
            preview,
            app_data_dir: app_data_dir.clone(),
            prefs,
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            hovered_tab: None,
            sidebar_open: true,
            sidebar_open_docs_expanded: false,
            sidebar_folder_expanded: true,
            sidebar_recent_expanded: false,
            toc_pinned: toc_auto_open,
            toc_narrow_open: false,
            toc_hover: false,
            toc_collapsed: HashSet::new(),
            folder_root: None,
            folder_entries: Vec::new(),
            recent_paths: Vec::new(),
            overlay: OverlayKind::None,
            wb_focus,
            modal_was_open: false,
            modal_was_palette: false,
            modal_was_settings: false,
            cached_custom_themes: Vec::new(),
            cached_custom_themes_dark: None,
            force_quit_confirmed: false,
            close_after_save: None,
            export_inputs_dirty: false,
            last_theme: Some(initial_theme_key),
            cmd_palette_selected: 0,
            cmd_palette_scroll: ScrollHandle::new(),
            toast: None,
            toast_seq: 0,
            find: FindState::default(),
            export: ExportDialogState::default(),
            recording_shortcut_id: None,
            shortcut_notice: None,
            open_font_picker: None,
            dirty_since: None,
            last_checkpoint_at: Instant::now(),
            recovery,
            image_cache,
            sidebar_filter_input,
            find_query_input,
            find_replace_input,
            cmd_palette_input,
            exp_title_input,
            exp_subtitle_input,
            exp_author_input,
            exp_date_input,
            font_search_input,
            set_assets_input,
            link_input,
            link_input_needs_focus: false,
            sidebar_scroll: ScrollHandle::new(),
            toc_scroll: ScrollHandle::new(),
            tab_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            font_picker_scroll: ScrollHandle::new(),
            localized_subs: Vec::new(),
            _subs: subs,
        };
        wb.localized_subs = wb.subscribe_localized_inputs(cx);

        // Restore recovery journal if not in preview mode
        let mut restored_dirty = false;
        let mut missing_clean_files = 0usize;
        if !preview && let Ok(Some(journal)) = load_recovery_journal(&app_data_dir) {
            wb.recent_paths = journal.recent_paths;
            if let Some(folder) = journal.folder_root
                && folder.is_dir()
            {
                wb.folder_entries = scan_workspace_folder(&folder);
                wb.folder_root = Some(folder);
            }
            for rdoc in journal.docs {
                if let Some(p) = &rdoc.path
                    && !rdoc.dirty
                {
                    if p.is_file() {
                        if wb.open_file_sync(p, false, window, cx).is_ok()
                            && let Some(last) = wb.tabs.last()
                        {
                            Workbench::restore_tab_viewport(
                                last,
                                rdoc.cursor_byte,
                                rdoc.scroll_y_bits,
                                cx,
                            );
                        }
                    } else {
                        missing_clean_files += 1;
                    }
                    continue;
                }
                let mode = match rdoc.view_mode.as_str() {
                    "source" => ViewMode::Source,
                    "reading" => ViewMode::Reading,
                    _ => ViewMode::LivePreview,
                };
                wb.push_tab_with_content(
                    NewTabArgs {
                        title: rdoc.title,
                        path: rdoc.path,
                        file: None,
                        saved_sha256: rdoc.saved_sha256,
                        force_crlf: rdoc.line_ending_crlf,
                        content: rdoc.content,
                        mode,
                        recovered: rdoc.dirty,
                    },
                    window,
                    cx,
                );
                if let Some(last) = wb.tabs.last() {
                    Workbench::restore_tab_viewport(last, rdoc.cursor_byte, rdoc.scroll_y_bits, cx);
                }
                if rdoc.dirty {
                    restored_dirty = true;
                }
            }
            if !wb.tabs.is_empty() {
                wb.active_tab = journal.active_tab.min(wb.tabs.len() - 1);
            }
        }

        if !initial_paths.is_empty() {
            wb.open_external_paths(initial_paths, window, cx);
        }
        if wb.tabs.is_empty() {
            wb.push_tab_with_content(
                NewTabArgs {
                    title: tr(wb.prefs.language, "app.untitled"),
                    path: None,
                    file: None,
                    saved_sha256: None,
                    force_crlf: false,
                    content: WELCOME_SAMPLE.to_owned(),
                    mode: ViewMode::LivePreview,
                    recovered: false,
                },
                window,
                cx,
            );
            // Set welcome sample as baseline so initial launch isn't falsely dirty
            if let Some(tab) = wb.tabs.first_mut() {
                tab.saved = Arc::from(tab.writer.read(cx).markdown_source());
                tab.is_initial_welcome = true;
            }
        }
        if restored_dirty {
            let msg = if wb.prefs.language.is_english() {
                "Restored previous session & unsaved drafts"
            } else {
                "已恢复上次会话与未保存草稿"
            };
            wb.show_toast(FeedbackTone::Info, msg, cx);
        } else if missing_clean_files > 0 {
            let msg = if wb.prefs.language.is_english() {
                format!("Skipped {missing_clean_files} moved or deleted file(s)")
            } else {
                format!("已跳过 {missing_clean_files} 个已移动或删除的历史文件")
            };
            wb.show_toast(FeedbackTone::Warning, msg, cx);
        }

        wb.sync_export_templates();
        wb.apply_prefs_to_tabs(cx);
        wb.focus_tab(wb.active_tab, window, cx);

        // Background recovery checkpoint timer (750ms idle / 5s continuous edit)
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let keep_going = cx.update(|cx| {
                    let Some(entity) = this.upgrade() else {
                        return false;
                    };
                    entity.update(cx, |wb, cx| {
                        wb.maybe_flush_checkpoint(cx);
                    });
                    true
                });
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        wb
    }

    fn subscribe_localized_inputs(&self, cx: &mut Context<Self>) -> Vec<Subscription> {
        vec![
            cx.subscribe(&self.sidebar_filter_input, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(&self.find_query_input, |this, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.find.query = inp.read(cx).value().to_string();
                    this.refresh_find_matches(cx);
                } else if matches!(ev, InputEvent::PressEnter { shift, .. } if !shift) {
                    this.step_find_match(true, cx);
                } else if matches!(ev, InputEvent::PressEnter { shift: true, .. }) {
                    this.step_find_match(false, cx);
                }
            }),
            cx.subscribe(
                &self.find_replace_input,
                |this, inp, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.find.replacement = inp.read(cx).value().to_string();
                    }
                },
            ),
            cx.subscribe(&self.cmd_palette_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.cmd_palette_selected = 0;
                    this.cmd_palette_scroll.scroll_to_item(0);
                    cx.notify();
                }
            }),
            cx.subscribe(&self.font_search_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.font_picker_scroll.set_offset(point(px(0.0), px(0.0)));
                    cx.notify();
                }
            }),
        ]
    }

    fn rebuild_localized_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.prefs.language;
        let sb_val = self.sidebar_filter_input.read(cx).value().to_string();
        let fq_val = self.find_query_input.read(cx).value().to_string();
        let fr_val = self.find_replace_input.read(cx).value().to_string();
        let cp_val = self.cmd_palette_input.read(cx).value().to_string();
        let fs_val = self.font_search_input.read(cx).value().to_string();

        self.sidebar_filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(sb_val)
                .placeholder(tr(lang, "sidebar.filter_placeholder"))
        });
        self.find_query_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(fq_val)
                .placeholder(tr(lang, "find.find_placeholder"))
        });
        self.find_replace_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(fr_val)
                .placeholder(tr(lang, "find.replace_placeholder"))
        });
        self.cmd_palette_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(cp_val)
                .placeholder(if lang.is_english() {
                    "Search commands, tabs, or headings..."
                } else {
                    "输入命令、文件名或标题..."
                })
        });
        self.font_search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(fs_val)
                .placeholder(if lang.is_english() {
                    "Search system fonts..."
                } else {
                    "搜索系统字体..."
                })
        });
        self.localized_subs = self.subscribe_localized_inputs(cx);
    }

    fn format_shortcut_hint(&self, id: &str) -> String {
        let raw = self.prefs.effective_shortcut(id).unwrap_or("");
        if raw.is_empty() {
            return String::new();
        }
        format_shortcut_display(raw)
    }

    fn focus_tab(&self, idx: usize, window: &mut Window, cx: &mut App) {
        if let Some(tab) = self.tabs.get(idx) {
            let fh = tab.writer.read(cx).focus_handle_clone();
            window.focus(&fh, cx);
        }
    }

    fn on_active_tab_changed(&mut self, cx: &mut Context<Self>) {
        self.toc_collapsed.clear();
        self.find.scope = None;
        if self.find.open {
            self.refresh_find_matches(cx);
        } else {
            self.find.matches.clear();
            self.find.active_match = None;
            for (i, t) in self.tabs.iter().enumerate() {
                if i != self.active_tab {
                    t.writer.update(cx, |v, cx| v.clear_search_highlights(cx));
                }
            }
        }
    }

    fn switch_to_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.active_tab = idx;
        self.tab_scroll.scroll_to_item(idx);
        self.on_active_tab_changed(cx);
        if !Self::is_blocking_overlay(&self.overlay) {
            self.focus_tab(idx, window, cx);
        }
        cx.notify();
    }

    fn tab_display_labels(&self) -> Vec<String> {
        let items: Vec<(String, Option<&Path>)> = self
            .tabs
            .iter()
            .map(|t| (t.title.clone(), t.path.as_deref()))
            .collect();
        compute_tab_display_labels(&items)
    }

    fn build_open_tab_summaries(&self, cx: &App) -> Vec<OpenTabSummary> {
        let labels = self.tab_display_labels();
        self.tabs
            .iter()
            .enumerate()
            .map(|(idx, tab)| {
                let tooltip = tab
                    .path
                    .as_deref()
                    .map(display_path)
                    .unwrap_or_else(|| tab.title.clone());
                OpenTabSummary {
                    id: tab.id,
                    label: labels
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| tab.title.clone()),
                    tooltip,
                    active: idx == self.active_tab,
                    dirty: tab.is_dirty(cx),
                    read_only: tab.writer.read(cx).read_only,
                }
            })
            .collect()
    }

    fn focus_input(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
        let fh = input.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    }

    fn current_palette(&self, window: &Window) -> Palette {
        resolve_palette(
            &self.prefs.theme_family,
            self.prefs.appearance,
            window,
            (!self.preview).then_some(self.app_data_dir.as_path()),
        )
    }

    fn sync_theme(&mut self, window: &Window, cx: &mut App) {
        let pal = self.current_palette(window);
        let key = (
            self.prefs.theme_family.clone(),
            pal.dark,
            self.prefs.ui_scale,
            self.prefs.ui_font.clone(),
            self.prefs.code_font.clone(),
        );
        if self.last_theme.as_ref() != Some(&key) {
            pal.apply_with_typography(
                f32::from(self.prefs.ui_scale),
                &self.prefs.ui_font,
                &self.prefs.code_font,
                cx,
            );
            self.last_theme = Some(key);
            for tab in &self.tabs {
                tab.writer.update(cx, |v, cx| {
                    v.palette = pal;
                    cx.notify();
                });
            }
        }
    }

    fn sync_export_templates(&mut self) {
        let custom = (!self.preview).then(|| user_templates_dir(&self.app_data_dir));
        self.export.templates = list_templates(custom.as_deref());
        self.export.template_id = self.prefs.default_typst_template.clone();
    }

    fn persist_prefs(&self) {
        if !self.preview {
            let _ = save_preferences(&self.app_data_dir, &self.prefs);
        }
    }

    fn toggle_paragraph_focus_pref(&mut self, cx: &mut App) {
        self.prefs.paragraph_focus = !self.prefs.paragraph_focus;
        self.persist_prefs();
        self.apply_prefs_to_tabs(cx);
    }

    fn toggle_typewriter_pref(&mut self, cx: &mut App) {
        self.prefs.typewriter = !self.prefs.typewriter;
        self.persist_prefs();
        self.apply_prefs_to_tabs(cx);
    }

    fn apply_prefs_to_tabs(&self, cx: &mut App) {
        let prose_font = resolve_prose_font(&self.prefs.prose_font, cx);
        let code_font = resolve_code_font(&self.prefs.code_font, cx);
        let prose_preset = ProseFontPreset::from_pref(&self.prefs.prose_font);
        let english = self.prefs.language.is_english();
        crate::desktop::editor_i18n::set_english(english);
        self.image_cache
            .set_allow_remote(self.prefs.allow_remote_images);
        for tab in &self.tabs {
            tab.writer.update(cx, |v, cx| {
                v.prose_font = prose_preset;
                v.serif = prose_preset == ProseFontPreset::Serif;
                v.prose_font_family = prose_font.to_string();
                v.code_font_family = code_font.to_string();
                v.prose_size = self.prefs.font_size;
                v.line_height_ratio = f32::from(self.prefs.line_height_x100) / 100.0;
                v.code_size = f32::from(self.prefs.code_size);
                v.table_auto_width = self.prefs.table_auto_width;
                v.auto_pairs = self.prefs.auto_pairs;
                v.tab_size = self.prefs.tab_size;
                v.paragraph_focus = self.prefs.paragraph_focus;
                v.typewriter = self.prefs.typewriter;
                v.column = self.prefs.column_tier.width_px();
                v.load_remote_images = self.prefs.allow_remote_images;
                v.set_english(english);
                cx.notify();
            });
        }
    }

    fn push_tab_with_content(
        &mut self,
        args: NewTabArgs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let NewTabArgs {
            title,
            path,
            file,
            saved_sha256,
            force_crlf,
            content,
            mode,
            recovered,
        } = args;
        let file = file.or_else(|| {
            let p = path.as_ref()?;
            let sha = saved_sha256?;
            Some(FileSnapshot {
                path: p.clone(),
                sha256_hex: sha,
                byte_len: 0,
                modified_nanos: 0,
            })
        });
        let pal = self.current_palette(window);
        let id = self.next_tab_id;
        self.next_tab_id += 1;

        let initial_content = if force_crlf && !content.contains("\r\n") {
            crate::document::apply_line_ending(&content, crate::document::LineEnding::Crlf)
        } else {
            content
        };
        let saved: Arc<str> = if recovered {
            Arc::from("")
        } else {
            Arc::from(initial_content.as_str())
        };
        let input_blocked = Self::is_blocking_overlay(&self.overlay);
        let prose_font = resolve_prose_font(&self.prefs.prose_font, cx);
        let code_font = resolve_code_font(&self.prefs.code_font, cx);
        let prose_preset = ProseFontPreset::from_pref(&self.prefs.prose_font);
        let english = self.prefs.language.is_english();
        let allow_remote = self.prefs.allow_remote_images;
        let base_dir = path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let img_cache = self.image_cache.clone();
        let writer = cx.new(|cx| {
            let mut v = Writer::new(initial_content, pal, cx);
            if force_crlf {
                v.prose.set_crlf(true);
            }
            v.base_dir = base_dir;
            v.image_cache = img_cache;
            v.load_remote_images = allow_remote;
            v.input_blocked = input_blocked;
            v.prose_font = prose_preset;
            v.serif = prose_preset == ProseFontPreset::Serif;
            v.prose_font_family = prose_font.to_string();
            v.code_font_family = code_font.to_string();
            v.prose_size = self.prefs.font_size;
            v.line_height_ratio = f32::from(self.prefs.line_height_x100) / 100.0;
            v.code_size = f32::from(self.prefs.code_size);
            v.table_auto_width = self.prefs.table_auto_width;
            v.auto_pairs = self.prefs.auto_pairs;
            v.tab_size = self.prefs.tab_size;
            v.paragraph_focus = self.prefs.paragraph_focus;
            v.typewriter = self.prefs.typewriter;
            v.column = self.prefs.column_tier.width_px();
            v.set_english(english);
            v.set_view_mode_cx(mode, cx);
            v
        });

        let tab_writer_id = writer.entity_id();
        let sub = cx.subscribe_in(
            &writer,
            window,
            move |this, _, ev: &Changed, window, cx| match ev {
                Changed::Text => {
                    this.dirty_since.get_or_insert_with(Instant::now);
                    if this.find.open {
                        this.refresh_find_matches(cx);
                    }
                    cx.notify();
                }
                Changed::Selection | Changed::Code(_) => {
                    cx.notify();
                }
                Changed::Link => {
                    let cur = this
                        .tabs
                        .iter()
                        .find(|t| t.writer.entity_id() == tab_writer_id)
                        .and_then(|t| t.writer.read(cx).current_link_href())
                        .unwrap_or_default();
                    this.link_input
                        .update(cx, |inp, cx| inp.set_value(cur, window, cx));
                    this.link_input_needs_focus = true;
                    this.overlay = OverlayKind::LinkDialog;
                    cx.notify();
                }
                Changed::OpenTarget(target) => {
                    this.handle_open_target(target, tab_writer_id, window, cx);
                }
                Changed::PasteImage(payload) => {
                    this.handle_paste_image_payload(payload.clone(), tab_writer_id, window, cx);
                }
                Changed::PasteImageFiles(paths) => {
                    this.handle_paste_image_files(paths.clone(), tab_writer_id, window, cx);
                }
                Changed::PickImage => {
                    this.prompt_insert_image(tab_writer_id, window, cx);
                }
                Changed::Lightbox(content) => {
                    this.overlay = OverlayKind::Lightbox(content.clone());
                    cx.notify();
                }
                Changed::EnterWriteMode => {
                    if let Some(tab) = this
                        .tabs
                        .iter()
                        .find(|t| t.writer.entity_id() == tab_writer_id)
                    {
                        tab.writer.update(cx, |v, cx| {
                            v.set_view_mode(ViewMode::LivePreview, window, cx)
                        });
                        cx.notify();
                    }
                }
                Changed::ReadOnlyHint => {
                    let msg = if this.prefs.language.is_english() {
                        "Currently in Reading Mode. Switch to Preview or Source Mode to edit."
                    } else {
                        "当前为只读阅读模式，请切换到实时渲染或源码模式后再编辑。"
                    };
                    this.show_toast(FeedbackTone::Info, msg, cx);
                }
                Changed::ContextMenu(pos) => {
                    this.overlay = OverlayKind::EditorContextMenu(*pos);
                    cx.notify();
                }
            },
        );

        self.tabs.push(TabState {
            id,
            title,
            path,
            file,
            saved,
            conflict: false,
            recovered,
            is_initial_welcome: false,
            writer,
            _sub: sub,
        });
        self.active_tab = self.tabs.len() - 1;
        self.tab_scroll.scroll_to_item(self.active_tab);
        self.on_active_tab_changed(cx);
    }

    fn save_image_payload_for_tab(
        &self,
        doc_path: Option<&Path>,
        bytes: &[u8],
        format: MediaFormat,
    ) -> Result<String, StorageError> {
        if format == MediaFormat::Png {
            let (_, rel) = save_image_asset(doc_path, &self.prefs.assets_subdir, bytes)?;
            return Ok(rel);
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static EXTRA_IMAGE_SEQ: AtomicU64 = AtomicU64::new(1);
        let base_dir = doc_path
            .and_then(|p| p.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(unsaved_assets_base_dir);
        let folder_name = {
            let cleaned = self.prefs.assets_subdir.trim().trim_matches('/');
            if cleaned.is_empty() {
                "assets".to_owned()
            } else {
                cleaned.to_owned()
            }
        };
        let target_dir = base_dir.join(&folder_name);
        std::fs::create_dir_all(&target_dir)?;
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
        let seq = EXTRA_IMAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let file_name = format!("img-{ts}-{seq}.{}", format.ext());
        let abs_path = target_dir.join(&file_name);
        write_atomic_file(&abs_path, bytes)?;
        Ok(format!("{folder_name}/{file_name}"))
    }

    fn handle_paste_image_payload(
        &mut self,
        payload: ImagePayload,
        writer_id: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self
            .tabs
            .iter()
            .position(|t| t.writer.entity_id() == writer_id)
        else {
            return;
        };
        let doc_path = self.tabs[pos].path.clone();
        match self.save_image_payload_for_tab(doc_path.as_deref(), &payload.bytes, payload.format) {
            Ok(rel) => {
                let alt = if payload.alt.is_empty() {
                    "image"
                } else {
                    payload.alt.as_str()
                };
                self.tabs[pos]
                    .writer
                    .update(cx, |v, cx| v.insert_image_markdown(alt, &rel, window, cx));
            }
            Err(err) => self.show_toast(FeedbackTone::Error, err.to_string(), cx),
        }
    }

    fn handle_paste_image_files(
        &mut self,
        paths: Vec<PathBuf>,
        writer_id: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pos) = self
            .tabs
            .iter()
            .position(|t| t.writer.entity_id() == writer_id)
        else {
            return;
        };
        let doc_path = self.tabs[pos].path.clone();
        for path in paths {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Some(fmt) = MediaFormat::sniff(&bytes, path.extension().and_then(|e| e.to_str()))
            else {
                continue;
            };
            match self.save_image_payload_for_tab(doc_path.as_deref(), &bytes, fmt) {
                Ok(rel) => {
                    let alt = path.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
                    self.tabs[pos]
                        .writer
                        .update(cx, |v, cx| v.insert_image_markdown(alt, &rel, window, cx));
                }
                Err(err) => self.show_toast(FeedbackTone::Error, err.to_string(), cx),
            }
        }
    }

    fn prompt_insert_image(
        &mut self,
        writer_id: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = if self.prefs.language.is_english() {
            "Insert Image"
        } else {
            "选择图片"
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(prompt.into()),
        });
        let ent = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let imgs: Vec<PathBuf> = paths.into_iter().filter(|p| is_image_path(p)).collect();
                if !imgs.is_empty() {
                    let _ = cx.update(|window, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.handle_paste_image_files(imgs, writer_id, window, cx);
                        });
                    });
                }
            }
        })
        .detach();
    }

    fn handle_open_target(
        &mut self,
        target: &str,
        writer_id: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(frag) = trimmed.strip_prefix('#') {
            if let Some(tab) = self.tabs.iter().find(|t| t.writer.entity_id() == writer_id) {
                let headings = tab.writer.read(cx).outline_headings();
                if let Some(pos) = crate::mv_core::markdown::resolve_heading_anchor(&headings, frag)
                {
                    tab.writer
                        .update(cx, |v, cx| v.jump_to_outline_pos(pos, window, cx));
                }
            }
            return;
        }
        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            cx.open_url(trimmed);
            return;
        }
        let base_dir = self
            .tabs
            .iter()
            .find(|t| t.writer.entity_id() == writer_id)
            .and_then(|t| t.path.as_deref())
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let rel_path = Path::new(trimmed);
        let candidate = if rel_path.is_absolute() {
            rel_path.to_path_buf()
        } else if let Some(dir) = base_dir {
            dir.join(rel_path)
        } else {
            rel_path.to_path_buf()
        };
        if candidate.is_file() {
            let ext = candidate
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "md" | "markdown" | "txt") {
                if let Err(err) = self.open_file_sync(&candidate, false, window, cx) {
                    self.show_toast(FeedbackTone::Error, err, cx);
                }
            } else {
                cx.open_url(&encode_file_url(&candidate));
            }
        }
    }

    fn same_file_path(a: &Path, b: &Path) -> bool {
        if a == b {
            return true;
        }
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(ca), Ok(cb)) => ca == cb,
            _ => {
                #[cfg(windows)]
                {
                    let na = a.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
                    let nb = b.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
                    na == nb
                }
                #[cfg(not(windows))]
                {
                    false
                }
            }
        }
    }

    fn record_recent(&mut self, path: &Path, cx: &App) {
        self.recent_paths.retain(|p| !Self::same_file_path(p, path));
        self.recent_paths.insert(0, path.to_path_buf());
        if self.recent_paths.len() > 20 {
            self.recent_paths.truncate(20);
        }
        if !self.preview {
            super::sync_windows_jumplist(&self.recent_paths, cx);
        }
    }

    fn open_workspace_folder(&mut self, dir: PathBuf) {
        self.folder_entries = scan_workspace_folder(&dir);
        self.folder_root = Some(dir);
        self.sidebar_open = true;
        self.dirty_since = Some(Instant::now());
    }

    pub fn open_external_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut opened = 0usize;
        let mut first_err: Option<String> = None;
        for p in paths {
            if p.is_dir() {
                self.open_workspace_folder(p);
            } else if p.is_file() {
                match self.open_file_sync(&p, self.prefs.external_open_readonly, window, cx) {
                    Ok(()) => opened += 1,
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                }
            }
        }
        if let Some(err) = first_err {
            self.show_toast(FeedbackTone::Error, err, cx);
        } else if opened > 1 {
            let msg = if self.prefs.language.is_english() {
                format!("Opened {opened} documents")
            } else {
                format!("已打开 {opened} 个文档")
            };
            self.show_toast(FeedbackTone::Success, msg, cx);
        }
        cx.notify();
    }

    fn open_file_sync(
        &mut self,
        path: &Path,
        external_readonly: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(existing) = self.tabs.iter().position(|t| {
            t.path
                .as_deref()
                .is_some_and(|p| Self::same_file_path(p, path))
        }) {
            self.switch_to_tab(existing, window, cx);
            return Ok(());
        }

        let replace_blank = self.tabs.len() == 1
            && self.tabs[0].path.is_none()
            && !self.tabs[0].is_dirty(cx)
            && (self.tabs[0].is_initial_welcome
                || self.tabs[0].writer.read(cx).markdown_source().is_empty());
        let replace_single = !self.prefs.multi_tab
            && !self.tabs.is_empty()
            && self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| !t.is_dirty(cx));

        if !replace_blank && !replace_single && self.tabs.len() >= MAX_OPEN_TABS {
            return Err(if self.prefs.language.is_english() {
                format!("Maximum {MAX_OPEN_TABS} open tabs reached")
            } else {
                format!("最多支持同时打开 {MAX_OPEN_TABS} 个标签页")
            });
        }

        let loaded = read_markdown_file(path).map_err(|e| e.to_string())?;
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Document")
            .to_owned();
        let mode = if external_readonly {
            ViewMode::Reading
        } else {
            ViewMode::LivePreview
        };

        if replace_blank {
            self.tabs.clear();
            self.active_tab = 0;
        } else if replace_single {
            self.tabs.remove(self.active_tab);
            self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
        }

        self.push_tab_with_content(
            NewTabArgs {
                title,
                path: Some(path.to_path_buf()),
                file: Some(loaded.snapshot),
                saved_sha256: None,
                force_crlf: false,
                content: loaded.text,
                mode,
                recovered: false,
            },
            window,
            cx,
        );
        self.record_recent(path, cx);
        self.dirty_since = Some(Instant::now());
        if !Self::is_blocking_overlay(&self.overlay) {
            self.focus_tab(self.active_tab, window, cx);
        }
        Ok(())
    }

    fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() >= MAX_OPEN_TABS {
            let msg = if self.prefs.language.is_english() {
                format!("Maximum {MAX_OPEN_TABS} open tabs reached")
            } else {
                format!("最多支持同时打开 {MAX_OPEN_TABS} 个标签页")
            };
            self.show_toast(FeedbackTone::Warning, msg, cx);
            return;
        }
        self.push_tab_with_content(
            NewTabArgs {
                title: tr(self.prefs.language, "app.untitled"),
                path: None,
                file: None,
                saved_sha256: None,
                force_crlf: false,
                content: String::new(),
                mode: ViewMode::LivePreview,
                recovered: false,
            },
            window,
            cx,
        );
        self.focus_tab(self.active_tab, window, cx);
        cx.notify();
    }

    fn prompt_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = if self.prefs.language.is_english() {
            "Open Markdown Files"
        } else {
            "打开 Markdown 文件"
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(prompt.into()),
        });
        let ent = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = cx.update(|window, cx| {
                    ent.update(cx, |wb, cx| {
                        let mut opened = 0usize;
                        let mut first_err: Option<String> = None;
                        for p in paths {
                            if p.is_file() {
                                match wb.open_file_sync(&p, false, window, cx) {
                                    Ok(()) => opened += 1,
                                    Err(err) => {
                                        if first_err.is_none() {
                                            first_err = Some(err);
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(err) = first_err {
                            wb.show_toast(FeedbackTone::Error, err, cx);
                        } else if opened > 1 {
                            let msg = if wb.prefs.language.is_english() {
                                format!("Opened {opened} documents")
                            } else {
                                format!("已打开 {opened} 个文档")
                            };
                            wb.show_toast(FeedbackTone::Success, msg, cx);
                        }
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    fn prompt_open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = if self.prefs.language.is_english() {
            "Select Workspace Folder"
        } else {
            "选择工作区文件夹"
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        let ent = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = cx.update(|_, cx| {
                    ent.update(cx, |wb, cx| {
                        for p in paths {
                            if p.is_dir() {
                                wb.open_workspace_folder(p);
                            }
                        }
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    fn save_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_tab_at(self.active_tab, false, window, cx);
    }

    fn format_content_for_save(&self, source: &str) -> String {
        match self.prefs.line_ending {
            LineEndingPref::Preserve => source.to_owned(),
            LineEndingPref::Lf => source.replace("\r\n", "\n"),
            LineEndingPref::Crlf => {
                let lf = source.replace("\r\n", "\n");
                crate::document::apply_line_ending(&lf, crate::document::LineEnding::Crlf)
            }
        }
    }

    fn save_tab_at(
        &mut self,
        idx: usize,
        force_save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if !force_save_as && let Some(path) = tab.path.clone() {
            let expected = tab.file.clone();
            let raw_source = tab.writer.update(cx, |v, _| v.snapshot_markdown());
            let text = self.format_content_for_save(&raw_source);
            let target_crlf = text.contains("\r\n");
            let norm_saved: Arc<str> = Arc::from(text.as_str());
            match save_markdown_guarded(&path, &text, expected.as_ref()) {
                Ok(snap) => {
                    if let Some(t) = self.tabs.get_mut(idx) {
                        t.writer.update(cx, |v, _| v.set_crlf_silent(target_crlf));
                        t.file = Some(snap);
                        t.saved = norm_saved;
                        t.conflict = false;
                        t.recovered = false;
                        t.is_initial_welcome = false;
                    }
                    let msg = if self.prefs.language.is_english() {
                        format!("Saved {}", display_path(&path))
                    } else {
                        format!("已保存 {}", display_path(&path))
                    };
                    self.show_toast(FeedbackTone::Success, msg, cx);
                    self.dirty_since = Some(Instant::now());
                }
                Err(StorageError::ExternalConflict(_)) => {
                    if let Some(t) = self.tabs.get_mut(idx) {
                        t.conflict = true;
                    }
                    self.overlay = OverlayKind::ConflictDialog { tab_idx: idx };
                }
                Err(err) => {
                    self.show_toast(FeedbackTone::Error, err.to_string(), cx);
                }
            }
            cx.notify();
            return;
        }

        // Save As flow
        let start_dir = tab
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .or(self.folder_root.as_deref())
            .map(Path::to_path_buf)
            .unwrap_or_else(default_user_dir);
        let suggested = tab
            .path
            .as_deref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("untitled.md")
            .to_owned();

        let rx = cx.prompt_for_new_path(&start_dir, Some(&suggested));
        let ent = cx.entity();
        let tab_id = tab.id;
        cx.spawn_in(window, async move |_, cx| {
            let saved_dest = match rx.await {
                Ok(Ok(Some(dest))) => dest,
                _ => {
                    let _ = cx.update(|_, cx| {
                        ent.update(cx, |wb, _| {
                            if wb.close_after_save == Some(PendingClose::Tab(tab_id)) {
                                wb.close_after_save = None;
                            }
                        });
                    });
                    return;
                }
            };
            let _ = cx.update(|window, cx| {
                ent.update(cx, |wb, cx| {
                    let Some(pos) = wb.tabs.iter().position(|t| t.id == tab_id) else {
                        return;
                    };
                    let raw_source = wb.tabs[pos].writer.update(cx, |v, _| v.snapshot_markdown());
                    let content = wb.format_content_for_save(&raw_source);
                    let norm_saved: Arc<str> = Arc::from(raw_source.as_str());
                    // Platform file prompt already asked confirmation if overwriting
                    match save_as_new_file(&saved_dest, &content, true) {
                        Ok(snap) => {
                            let title = saved_dest
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("Document")
                                .to_owned();
                            let t = &mut wb.tabs[pos];
                            t.path = Some(saved_dest.clone());
                            t.title = title;
                            t.file = Some(snap);
                            t.saved = norm_saved;
                            t.conflict = false;
                            t.recovered = false;
                            t.is_initial_welcome = false;
                            t.writer.update(cx, |c, cx| {
                                c.base_dir = saved_dest.parent().map(Path::to_path_buf);
                                cx.notify();
                            });
                            wb.record_recent(&saved_dest, cx);
                            let saved_msg = if wb.prefs.language.is_english() {
                                format!("Saved as {}", display_path(&saved_dest))
                            } else {
                                format!("已另存为 {}", display_path(&saved_dest))
                            };
                            wb.show_toast(FeedbackTone::Success, saved_msg, cx);
                            if wb.close_after_save == Some(PendingClose::Tab(tab_id)) {
                                wb.close_after_save = None;
                                wb.force_close_tab(pos, window, cx);
                            }
                            cx.notify();
                        }
                        Err(err) => {
                            wb.close_after_save = None;
                            wb.show_toast(FeedbackTone::Error, err.to_string(), cx);
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn reload_tab_from_disk(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(path) = self.tabs.get(idx).and_then(|t| t.path.clone()) else {
            return;
        };
        match read_markdown_file(&path) {
            Ok(loaded) => {
                let norm: Arc<str> = Arc::from(loaded.text.as_str());
                if let Some(t) = self.tabs.get_mut(idx) {
                    t.writer.update(cx, |v, cx| {
                        v.replace_document_markdown_cx(&loaded.text, cx);
                    });
                    t.file = Some(loaded.snapshot);
                    t.saved = norm;
                    t.conflict = false;
                    t.recovered = false;
                    t.is_initial_welcome = false;
                }
                if self.find.open && self.active_tab == idx {
                    self.refresh_find_matches(cx);
                }
                self.overlay = OverlayKind::None;
                let msg = if self.prefs.language.is_english() {
                    "Reloaded from disk (Ctrl+Z to undo)"
                } else {
                    "已重新加载磁盘版本（可 Ctrl+Z 撤销）"
                };
                self.show_toast(FeedbackTone::Success, msg, cx);
                cx.notify();
            }
            Err(err) => self.show_toast(FeedbackTone::Error, err.to_string(), cx),
        }
    }

    fn save_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut saved_count = 0usize;
        let mut first_untitled_dirty: Option<usize> = None;
        let mut has_conflict = false;

        for idx in 0..self.tabs.len() {
            if !self.tabs[idx].is_dirty(cx) {
                continue;
            }
            let Some(path) = self.tabs[idx].path.clone() else {
                if first_untitled_dirty.is_none() {
                    first_untitled_dirty = Some(idx);
                }
                continue;
            };
            let expected = self.tabs[idx].file.clone();
            let raw_source = self.tabs[idx]
                .writer
                .update(cx, |v, _| v.snapshot_markdown());
            let text = self.format_content_for_save(&raw_source);
            let target_crlf = text.contains("\r\n");
            let norm_saved: Arc<str> = Arc::from(text.as_str());
            match save_markdown_guarded(&path, &text, expected.as_ref()) {
                Ok(snap) => {
                    if let Some(t) = self.tabs.get_mut(idx) {
                        t.writer.update(cx, |v, _| v.set_crlf_silent(target_crlf));
                        t.file = Some(snap);
                        t.saved = norm_saved;
                        t.conflict = false;
                        t.recovered = false;
                        t.is_initial_welcome = false;
                    }
                    saved_count += 1;
                }
                Err(StorageError::ExternalConflict(_)) => {
                    if let Some(t) = self.tabs.get_mut(idx) {
                        t.conflict = true;
                    }
                    has_conflict = true;
                }
                Err(err) => {
                    self.show_toast(FeedbackTone::Error, err.to_string(), cx);
                    cx.notify();
                    return;
                }
            }
        }

        if saved_count > 0 {
            self.dirty_since = Some(Instant::now());
        }
        if has_conflict {
            let msg = if self.prefs.language.is_english() {
                "Some documents have external disk conflicts"
            } else {
                "部分文档与磁盘发生冲突，需单独处理"
            };
            self.show_toast(FeedbackTone::Warning, msg, cx);
        } else if let Some(untitled_idx) = first_untitled_dirty {
            if saved_count == 0 {
                self.save_tab_at(untitled_idx, true, window, cx);
            } else {
                let msg = if self.prefs.language.is_english() {
                    format!("Saved {saved_count} file(s); untitled tabs must be saved manually")
                } else {
                    format!("已保存 {saved_count} 篇文档；未命名文档需手动另存为")
                };
                self.show_toast(FeedbackTone::Warning, msg, cx);
            }
        } else if saved_count > 0 {
            let msg = if self.prefs.language.is_english() {
                format!("Saved {saved_count} document(s)")
            } else {
                format!("已保存 {saved_count} 篇文档")
            };
            self.show_toast(FeedbackTone::Success, msg, cx);
        } else {
            let msg = if self.prefs.language.is_english() {
                "All open documents are already saved"
            } else {
                "所有已打开文档均已保存"
            };
            self.show_toast(FeedbackTone::Info, msg, cx);
        }
        cx.notify();
    }

    fn close_tab_request(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if tab.is_dirty(cx) {
            self.overlay = OverlayKind::CloseConfirm { tab_idx: idx };
            cx.notify();
            return;
        }
        self.force_close_tab(idx, window, cx);
    }

    fn force_close_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let was_active = idx == self.active_tab;
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.push_tab_with_content(
                NewTabArgs {
                    title: tr(self.prefs.language, "app.untitled"),
                    path: None,
                    file: None,
                    saved_sha256: None,
                    force_crlf: false,
                    content: String::new(),
                    mode: ViewMode::LivePreview,
                    recovered: false,
                },
                window,
                cx,
            );
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        } else {
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
            if was_active {
                self.on_active_tab_changed(cx);
            }
        }
        self.overlay = OverlayKind::None;
        self.dirty_since = Some(Instant::now());
        self.focus_tab(self.active_tab, window, cx);
        cx.notify();
    }

    fn close_tabs_matching(
        &mut self,
        predicate: impl Fn(usize, &TabState, &App) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_active_id = self.tabs.get(self.active_tab).map(|t| t.id);
        let mut skipped_dirty = 0usize;
        for i in (0..self.tabs.len()).rev() {
            if !predicate(i, &self.tabs[i], cx) {
                continue;
            }
            if self.tabs[i].is_dirty(cx) {
                skipped_dirty += 1;
                continue;
            }
            self.tabs.remove(i);
        }
        if matches!(
            self.overlay,
            OverlayKind::TabContextMenu { .. } | OverlayKind::TabListMenu
        ) {
            self.overlay = OverlayKind::None;
        }
        if self.tabs.is_empty() {
            self.push_tab_with_content(
                NewTabArgs {
                    title: tr(self.prefs.language, "app.untitled"),
                    path: None,
                    file: None,
                    saved_sha256: None,
                    force_crlf: false,
                    content: String::new(),
                    mode: ViewMode::LivePreview,
                    recovered: false,
                },
                window,
                cx,
            );
        } else if let Some(new_idx) =
            prev_active_id.and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
        {
            self.active_tab = new_idx;
        } else {
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
            self.on_active_tab_changed(cx);
        }
        self.tab_scroll.scroll_to_item(self.active_tab);
        self.dirty_since = Some(Instant::now());
        if skipped_dirty > 0 {
            let msg = if self.prefs.language.is_english() {
                format!("Kept {skipped_dirty} unsaved tab(s)")
            } else {
                format!("已保留 {skipped_dirty} 篇未保存文档")
            };
            self.show_toast(FeedbackTone::Warning, msg, cx);
        }
        if !Self::is_blocking_overlay(&self.overlay) {
            self.focus_tab(self.active_tab, window, cx);
        }
        cx.notify();
    }

    fn close_other_tabs(&mut self, keep_idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keep_id) = self.tabs.get(keep_idx).map(|t| t.id) else {
            return;
        };
        self.close_tabs_matching(|_, tab, _| tab.id != keep_id, window, cx);
    }

    fn close_tabs_right(&mut self, pivot_idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tabs_matching(|idx, _, _| idx > pivot_idx, window, cx);
    }

    fn close_clean_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tabs_matching(|_, tab, cx| !tab.is_dirty(cx), window, cx);
    }

    fn create_new_file_in_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.folder_root.clone() else {
            return;
        };
        let mut seq = 1usize;
        let path = loop {
            let candidate = root.join(format!("note-{seq}.md"));
            if !candidate.exists() {
                break candidate;
            }
            seq += 1;
        };
        let initial = "# 新笔记\n\n";
        if let Err(err) = write_atomic_file(&path, initial.as_bytes()) {
            self.show_toast(FeedbackTone::Error, err.to_string(), cx);
            return;
        }
        self.folder_entries = scan_workspace_folder(&root);
        let _ = self.open_file_sync(&path, false, window, cx);
        cx.notify();
    }

    fn build_recovery_journal(&self, cx: &App) -> RecoveryJournal {
        let docs = self
            .tabs
            .iter()
            .map(|tab| {
                let c = tab.writer.read(cx);
                let dirty = tab.is_dirty(cx);
                let mode = match c.view_mode() {
                    ViewMode::LivePreview => "live",
                    ViewMode::Source => "source",
                    ViewMode::Reading => "reading",
                };
                RecoveryDoc {
                    id: tab.id,
                    title: tab.title.clone(),
                    path: tab.path.clone(),
                    content: if dirty || tab.path.is_none() {
                        c.markdown_source().to_owned()
                    } else {
                        String::new()
                    },
                    saved_sha256: tab.file.as_ref().map(|f| f.sha256_hex.clone()),
                    dirty,
                    line_ending_crlf: c.is_crlf(),
                    cursor_byte: c.active_outline_pos(),
                    scroll_y_bits: c.scroll_offset_y().to_bits(),
                    view_mode: mode.into(),
                }
            })
            .collect();

        RecoveryJournal {
            version: crate::session::SESSION_VERSION,
            generation: 0,
            active_tab: self.active_tab,
            folder_root: self.folder_root.clone(),
            recent_paths: self.recent_paths.clone(),
            docs,
        }
    }

    fn maybe_flush_checkpoint(&mut self, cx: &App) {
        if self.preview {
            return;
        }
        let Some(since) = self.dirty_since else {
            return;
        };
        let now = Instant::now();
        let idle_ready = now.duration_since(since) >= Duration::from_millis(750);
        let max_interval = now.duration_since(self.last_checkpoint_at) >= Duration::from_secs(5);
        if idle_ready || max_interval {
            self.dirty_since = None;
            self.last_checkpoint_at = now;
            let journal = self.build_recovery_journal(cx);
            self.recovery.enqueue(journal);
        }
    }

    pub fn handle_window_should_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let b = window.bounds();
        self.prefs.window_width = f32::from(b.size.width).clamp(800.0, 2400.0);
        self.prefs.window_height = f32::from(b.size.height).clamp(560.0, 1600.0);
        self.persist_prefs();

        if self.force_quit_confirmed {
            return true;
        }
        let dirty_count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
        if dirty_count == 0 {
            self.recovery.flush_sync(self.build_recovery_journal(cx));
            true
        } else {
            self.overlay = OverlayKind::ExitConfirm;
            cx.notify();
            false
        }
    }

    pub fn request_quit(&mut self, cx: &mut Context<Self>) {
        let dirty_count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
        if dirty_count == 0 {
            self.force_quit_confirmed = true;
            self.recovery.flush_sync(self.build_recovery_journal(cx));
            cx.quit();
        } else {
            self.overlay = OverlayKind::ExitConfirm;
            cx.notify();
        }
    }

    fn show_toast(&mut self, tone: FeedbackTone, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        self.toast = Some((tone, msg.into(), seq));
        let ent = cx.entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            cx.update(|cx| {
                ent.update(cx, |wb, cx| {
                    if wb.toast.as_ref().is_some_and(|t| t.2 == seq) {
                        wb.toast = None;
                        cx.notify();
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    // ---- Find & Replace ----

    fn open_find(&mut self, with_replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = true;
        self.find.show_replace = with_replace;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let w = tab.writer.read(cx);
            let selected = w.selected_plain_text();
            if !selected.is_empty() && !selected.contains('\n') {
                self.find.query = selected.clone();
                self.find_query_input
                    .update(cx, |inp, cx| inp.set_value(selected, window, cx));
            } else if !selected.is_empty() {
                if w.uses_prose_canvas() {
                    let s = w.prose.selection();
                    self.find.scope = Some((w.prose.revision(), true, s.from()..s.to()));
                } else {
                    let r = w.editor.selection().range();
                    self.find.scope = Some((w.editor.document.revision(), false, r));
                }
            }
        }
        self.refresh_find_matches(cx);
        Self::focus_input(&self.find_query_input, window, cx);
        cx.notify();
    }

    fn refresh_find_matches(&mut self, cx: &mut Context<Self>) {
        for (i, t) in self.tabs.iter().enumerate() {
            if i != self.active_tab {
                t.writer.update(cx, |v, cx| v.clear_search_highlights(cx));
            }
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let writer_ref = tab.writer.read(cx);
        let is_prose = writer_ref.uses_prose_canvas();
        if let Some((rev, was_prose, ref r)) = self.find.scope {
            let cur_rev = if is_prose {
                writer_ref.prose.revision()
            } else {
                writer_ref.editor.document.revision()
            };
            if was_prose != is_prose
                || cur_rev != rev
                || (!is_prose && r.end > writer_ref.markdown_source().len())
            {
                self.find.scope = None;
            }
        }
        if is_prose {
            let scope_range = self.find.scope.as_ref().map(|(_, _, r)| r.clone());
            match writer_ref.find_visual_matches_in_scope(
                &self.find.options,
                scope_range.is_some(),
                &self.find.query,
                scope_range,
            ) {
                Ok(matches) => {
                    self.find.regex_error = None;
                    let head = writer_ref.prose.selection().head();
                    self.find.active_match = next_match_index(&matches, head, true);
                    self.find.matches = matches;
                }
                Err(err) => {
                    self.find.regex_error = Some(err);
                    self.find.matches.clear();
                    self.find.active_match = None;
                }
            }
        } else {
            let scope_r = self.find.scope.as_ref().map(|(_, _, r)| r.clone());
            let src = writer_ref.markdown_source();
            let head = writer_ref.editor.selection().head;
            let res = find_matches(
                src,
                &self.find.query,
                self.find.options.clone(),
                scope_r.as_ref(),
            );
            self.find.regex_error = res.error;
            self.find.matches = res.matches;
            self.find.active_match = next_match_index(&self.find.matches, head, true);
            let active_r = self
                .find
                .active_match
                .and_then(|i| self.find.matches.get(i).cloned());
            let all_m = self.find.matches.clone();
            tab.writer.update(cx, |v, cx| {
                v.search_highlights = all_m;
                v.active_search_match = active_r;
                cx.notify();
            });
        }
    }

    fn step_find_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if self.find.matches.is_empty() {
            return;
        }
        let cur = self.find.active_match.unwrap_or(0);
        let next = if forward {
            (cur + 1) % self.find.matches.len()
        } else if cur == 0 {
            self.find.matches.len() - 1
        } else {
            cur - 1
        };
        self.find.active_match = Some(next);
        let target = self.find.matches[next].clone();
        let all_m = self.find.matches.clone();
        tab.writer.update(cx, |v, cx| {
            if v.uses_prose_canvas() {
                v.select_visual_match_cx(target, cx);
            } else {
                v.select_source_match_cx(all_m, Some(target), cx);
            }
        });
        cx.notify();
    }

    fn replace_current_match(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.find.active_match else {
            return;
        };
        let Some(m) = self.find.matches.get(idx).cloned() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let query = self.find.query.clone();
        let rep = self.find.replacement.clone();
        let opts = self.find.options.clone();
        tab.writer.update(cx, |v, cx| {
            if v.read_only {
                return;
            }
            if v.uses_prose_canvas() {
                let expanded = if opts.regex
                    && let Ok(re) = compile_pattern(&query, opts.clone())
                {
                    let matched = v.prose.doc().text_between(m.start, m.end, Some("\n"), None);
                    re.replace(&matched, rep.as_str()).into_owned()
                } else {
                    rep
                };
                v.replace_visual_ranges_cx(&[m], &expanded, cx);
            } else {
                let src = v.markdown_source().to_owned();
                if let Ok(re) = compile_pattern(&query, opts.clone())
                    && let Some(caps) = re.captures_at(&src, m.start).filter(|c| {
                        c.get(0)
                            .is_some_and(|x| x.start() == m.start && x.end() == m.end)
                    })
                {
                    let expanded = if opts.regex {
                        let mut out = String::new();
                        caps.expand(&rep, &mut out);
                        out
                    } else {
                        rep
                    }
                    .replace("\r\n", "\n");
                    v.replace_source_range_cx(m, &expanded, cx);
                }
            }
        });
        self.refresh_find_matches(cx);
    }

    fn replace_all_matches(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let query = self.find.query.clone();
        let rep = self.find.replacement.clone();
        let opts = self.find.options.clone();
        let matches = self.find.matches.clone();
        if matches.is_empty() {
            return;
        }
        let mut replaced_n = 0usize;
        tab.writer.update(cx, |v, cx| {
            if v.read_only {
                return;
            }
            if v.uses_prose_canvas() {
                if opts.regex {
                    if let Ok(re) = compile_pattern(&query, opts.clone()) {
                        for m in matches.iter().rev() {
                            let matched =
                                v.prose.doc().text_between(m.start, m.end, Some("\n"), None);
                            let expanded = re.replace(&matched, rep.as_str()).into_owned();
                            if v.prose
                                .replace_visual_matches(std::slice::from_ref(m), &expanded)
                            {
                                replaced_n += 1;
                            }
                        }
                        if replaced_n > 0 {
                            v.finish_visual_replace_cx(cx);
                            v.sync_line_endings_from_source();
                        }
                    }
                } else if v.replace_visual_ranges_cx(&matches, &rep, cx) {
                    replaced_n = matches.len();
                }
            } else if let Ok(re) = compile_pattern(&query, opts.clone()) {
                let source = v.markdown_source().to_owned();
                let mut out = String::with_capacity(source.len());
                let mut last = 0usize;
                for m in &matches {
                    if m.start >= last && m.end <= source.len() {
                        out.push_str(&source[last..m.start]);
                        if opts.regex {
                            if let Some(caps) = re.captures_at(&source, m.start) {
                                caps.expand(&rep, &mut out);
                            } else {
                                out.push_str(&rep);
                            }
                        } else {
                            out.push_str(&rep);
                        }
                        replaced_n += 1;
                        last = m.end;
                    }
                }
                out.push_str(&source[last..]);
                if replaced_n > 0 {
                    v.replace_source_all_with_baseline_cx(&source, &out, cx);
                }
            }
        });
        self.refresh_find_matches(cx);
        if replaced_n > 0 {
            let msg = if self.prefs.language.is_english() {
                format!("Replaced {replaced_n} matches")
            } else {
                format!("已替换 {replaced_n} 处")
            };
            self.show_toast(FeedbackTone::Success, msg, cx);
        }
    }

    // ---- Export ----

    fn open_export_dialog(&mut self, fmt: ExportFormat, cx: &mut Context<Self>) {
        self.sync_export_templates();
        self.export.format = fmt;
        self.export.error = None;
        self.export.logs.clear();
        self.export.last_output = None;
        self.export.typst_status = crate::export::typst::runner::detect_typst();
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let md = tab.writer.update(cx, |v, _| v.snapshot_markdown());
            let fm = parse_frontmatter(&md);
            let mut meta = default_metadata_for_doc(&md, &tab.title);
            if fm.show_cover.is_none() {
                meta.show_cover = self.prefs.default_show_cover;
            }
            if fm.show_toc.is_none() {
                meta.show_toc = self.prefs.default_show_toc;
            }
            self.export.metadata = meta;
        }
        self.export_inputs_dirty = true;
        self.overlay = OverlayKind::Export;
        cx.notify();
    }

    fn sync_export_inputs(&self, window: &mut Window, cx: &mut App) {
        let m = &self.export.metadata;
        self.exp_title_input
            .update(cx, |i, cx| i.set_value(m.title.clone(), window, cx));
        self.exp_subtitle_input
            .update(cx, |i, cx| i.set_value(m.subtitle.clone(), window, cx));
        self.exp_author_input
            .update(cx, |i, cx| i.set_value(m.author.clone(), window, cx));
        self.exp_date_input
            .update(cx, |i, cx| i.set_value(m.date.clone(), window, cx));
    }

    fn run_export(&mut self, typ_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        self.export.metadata.title = self.exp_title_input.read(cx).value().to_string();
        self.export.metadata.subtitle = self.exp_subtitle_input.read(cx).value().to_string();
        self.export.metadata.author = self.exp_author_input.read(cx).value().to_string();
        self.export.metadata.date = self.exp_date_input.read(cx).value().to_string();

        let ext = match (self.export.format, typ_only) {
            (ExportFormat::Html, _) => "html",
            (ExportFormat::TypstPdf, true) => "typ",
            (ExportFormat::TypstPdf, false) => "pdf",
        };
        let stem = tab
            .path
            .as_deref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("marktype-export");
        let suggested = format!("{stem}.{ext}");
        let start_dir = tab
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(default_user_dir);

        let rx = cx.prompt_for_new_path(&start_dir, Some(&suggested));
        let md_source = tab.writer.update(cx, |v, _| v.snapshot_markdown());
        let doc_dir = tab
            .path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let fmt = self.export.format;
        let meta = self.export.metadata.clone();
        let template_id = self.export.template_id.clone();
        let custom_dir = (!self.preview).then(|| user_templates_dir(&self.app_data_dir));
        let palette = self.current_palette(window);
        let inline_imgs = self.export.inline_html_images;
        let light_print = self.export.light_print;
        let english_export = self.prefs.language.is_english();
        let ent = cx.entity();

        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(dest))) = rx.await else {
                return;
            };
            let _ = cx.update(|_, cx| {
                ent.update(cx, |wb, cx| {
                    wb.export.running = true;
                    wb.export.error = None;
                    let start_msg = if wb.prefs.language.is_english() {
                        format!("Exporting to {} ...", dest.display())
                    } else {
                        format!("正在导出至 {} ...", dest.display())
                    };
                    wb.export.logs = vec![start_msg];
                    cx.notify();
                });
            });

            let dest_bg = dest.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mermaid_pal = if fmt == ExportFormat::TypstPdf || light_print {
                        THEME_FAMILIES[0].light
                    } else {
                        palette
                    };
                    let mermaid_cb = |code: &str| -> Option<String> {
                        render_mermaid_svg(code, mermaid_pal).map(|(svg, _, _)| svg)
                    };
                    match fmt {
                        ExportFormat::Html => {
                            let hl_cb = |lang: &str, code: &str| {
                                highlight::highlight_html(
                                    lang,
                                    code,
                                    if light_print { false } else { palette.dark },
                                )
                            };
                            let html = export_to_html(
                                &md_source,
                                HtmlExportOptions {
                                    title: &meta.title,
                                    palette: palette.to_export(),
                                    light_print,
                                    english: english_export,
                                    base_dir: doc_dir.as_deref(),
                                    inline_local_images: inline_imgs,
                                    highlight_code: Some(&hl_cb),
                                    render_mermaid: Some(&mermaid_cb),
                                },
                            );
                            let done_log = if english_export {
                                format!("Generated standalone HTML: {}", dest_bg.display())
                            } else {
                                format!("已生成独立 HTML：{}", dest_bg.display())
                            };
                            write_atomic_file(&dest_bg, html.as_bytes())
                                .map(|_| vec![done_log])
                                .map_err(|e| e.to_string())
                        }
                        ExportFormat::TypstPdf => run_typst_export(TypstExportRequest {
                            markdown: &md_source,
                            source_dir: doc_dir.as_deref(),
                            output_pdf_path: &dest_bg,
                            output_typ_only: typ_only,
                            template_id: &template_id,
                            custom_templates_dir: custom_dir.as_deref(),
                            metadata: meta,
                            render_mermaid: Some(&mermaid_cb),
                        })
                        .map(|r| r.logs),
                    }
                })
                .await;

            let _ = cx.update(|_, cx| {
                ent.update(cx, |wb, cx| {
                    wb.export.running = false;
                    match result {
                        Ok(logs) => {
                            wb.export.logs = logs;
                            wb.export.last_output = Some(dest.clone());
                            let msg = if wb.prefs.language.is_english() {
                                format!("Export complete: {}", dest.display())
                            } else {
                                format!("导出完成：{}", dest.display())
                            };
                            wb.show_toast(FeedbackTone::Success, msg, cx);
                        }
                        Err(err) => {
                            wb.export.error = Some(err.clone());
                            wb.export.logs.push(err);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn toggle_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            tab.writer.update(cx, |v, cx| {
                v.set_view_mode_cx(mode, cx);
            });
            if self.find.open {
                self.refresh_find_matches(cx);
            }
            cx.notify();
        }
    }

    fn toggle_reading_mode(&mut self, cx: &mut Context<Self>) {
        let next = if self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.writer.read(cx).read_only)
        {
            ViewMode::LivePreview
        } else {
            ViewMode::Reading
        };
        self.toggle_view_mode(next, cx);
    }

    fn toggle_toc(&mut self, wide_canvas: bool, cx: &mut Context<Self>) {
        if wide_canvas {
            self.toc_pinned = !self.toc_pinned;
            self.toc_hover = false;
        } else {
            self.toc_narrow_open = !self.toc_narrow_open;
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn build_toc_nodes(
        &self,
        headings: &[(usize, u8, String)],
        range: std::ops::Range<usize>,
        min_level: u8,
        active_heading: Option<usize>,
        surface: Palette,
        close_overlay: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut nodes = Vec::new();
        let mut idx = range.start;
        while idx < range.end {
            let (pos, level, ref text) = headings[idx];
            let mut child_end = idx + 1;
            while child_end < range.end && headings[child_end].1 > level {
                child_end += 1;
            }
            let has_children = child_end > idx + 1;
            let is_open = !self.toc_collapsed.contains(&idx);
            let is_current = active_heading == Some(idx);
            let rel_depth = f32::from(level.saturating_sub(min_level));
            let indent = rel_depth * 14.0;
            let ui_sz = f32::from(self.prefs.ui_scale) + 0.5;
            let subtle_ink = mix_rgb(surface.ink, surface.muted, 0.58);
            let title = if text.is_empty() {
                "#".to_owned()
            } else {
                text.clone()
            };
            let toc_fg: gpui_kit::Hsla = rgb(if is_current {
                surface.accent
            } else if level == min_level {
                surface.ink
            } else {
                subtle_ink
            })
            .into();

            let row = div()
                .w_full()
                .h(px(31.0))
                .pl(px(indent))
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(if has_children {
                    Button::new(("toc-fold", idx))
                        .ghost()
                        .size(px(18.0))
                        .p(px(0.0))
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .text_color(rgb(surface.muted))
                        .child(
                            icon(if is_open { "chevron" } else { "chevron-right" })
                                .with_size(px(12.0)),
                        )
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            if !wb.toc_collapsed.remove(&idx) {
                                wb.toc_collapsed.insert(idx);
                            }
                            cx.notify();
                        }))
                        .into_any_element()
                } else {
                    div().w(px(18.0)).flex_shrink_0().into_any_element()
                })
                .child(
                    Button::new(("toc-heading", pos))
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .h(px(29.0))
                        .px(px(8.0))
                        .rounded(px(7.0))
                        .text_color(toc_fg)
                        .when(is_current, |b| {
                            b.bg(Palette::hsla_alpha(
                                surface.accent,
                                if surface.dark { 0.14 } else { 0.08 },
                            ))
                        })
                        .cursor_pointer()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .when(is_current, |d| {
                                    d.child(
                                        div()
                                            .w(px(2.5))
                                            .h(px(14.0))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(rgb(surface.accent)),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(if level == min_level {
                                            ui_sz + 0.5
                                        } else {
                                            ui_sz
                                        }))
                                        .font_weight(if is_current || level == min_level {
                                            FontWeight::MEDIUM
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(title),
                                ),
                        )
                        .on_click(cx.listener(move |wb, _, window, cx| {
                            if close_overlay {
                                wb.toc_narrow_open = false;
                                wb.toc_hover = false;
                            }
                            if let Some(t) = wb.tabs.get(wb.active_tab) {
                                t.writer.update(cx, |v, cx| {
                                    v.jump_to_outline_pos(pos, window, cx);
                                    v.focus(window, cx);
                                });
                            }
                            cx.notify();
                        })),
                );
            nodes.push(row.into_any_element());
            if has_children && is_open {
                let mut children = self.build_toc_nodes(
                    headings,
                    (idx + 1)..child_end,
                    min_level,
                    active_heading,
                    surface,
                    close_overlay,
                    cx,
                );
                nodes.append(&mut children);
            }
            idx = child_end;
        }
        nodes
    }

    fn render_toc_tree(
        &self,
        headings: &[(usize, u8, String)],
        active_heading: Option<usize>,
        surface: Palette,
        close_overlay: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let min_level = headings.iter().map(|h| h.1).min().unwrap_or(1);
        let nodes = self.build_toc_nodes(
            headings,
            0..headings.len(),
            min_level,
            active_heading,
            surface,
            close_overlay,
            cx,
        );
        let list = div()
            .id(if close_overlay {
                "toc-peek-list"
            } else {
                "toc-inline-list"
            })
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.toc_scroll)
            .px(px(10.0))
            .py(px(4.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .children(nodes);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .vertical_scrollbar(&self.toc_scroll)
    }

    fn restore_tab_viewport(tab: &TabState, cursor_byte: usize, scroll_y_bits: u32, cx: &mut App) {
        tab.writer.update(cx, |v, cx| {
            v.restore_viewport_cx(cursor_byte, scroll_y_bits, cx);
        });
    }

    fn build_command_palette_rows(&self, cx: &Context<Self>) -> Vec<(String, String, UiCb)> {
        let english = self.prefs.language.is_english();
        let active_tab_ref = self.tabs.get(self.active_tab);
        let (active_headings, active_mode) = if let Some(tab) = active_tab_ref {
            let c = tab.writer.read(cx);
            (c.outline_headings(), c.view_mode())
        } else {
            (Vec::new(), ViewMode::LivePreview)
        };
        let query = self
            .cmd_palette_input
            .read(cx)
            .value()
            .to_string()
            .to_ascii_lowercase();

        let mut rows: Vec<(String, String, UiCb)> = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let title = t.title.clone();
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
        for (pos, level, title) in active_headings {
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
                        let canvas_w = f32::from(window.viewport_size().width)
                            - if wb.sidebar_open { 252.0 } else { 0.0 };
                        wb.toggle_toc(canvas_w >= 1040.0, cx);
                    });
                }),
            ));
        }

        rows.into_iter()
            .filter(|(l, _, _)| query.is_empty() || l.to_ascii_lowercase().contains(&query))
            .collect()
    }

    fn capture_modal_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let OverlayKind::Settings(SettingsTab::Shortcuts) = &self.overlay
            && let Some(target_id) = self.recording_shortcut_id.clone()
        {
            if ev.keystroke.key == "escape" {
                self.recording_shortcut_id = None;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if let Some(binding) = super::keystroke_to_binding(&ev.keystroke) {
                let english = self.prefs.language.is_english();
                let app_conflict = CUSTOMIZABLE_SHORTCUTS.iter().find(|s| {
                    s.id != target_id
                        && self.prefs.effective_shortcut(s.id) == Some(binding.as_str())
                });
                let canvas_conflict = super::canvas_reserved_keys()
                    .iter()
                    .any(|&k| k.eq_ignore_ascii_case(&binding));
                if let Some(other) = app_conflict {
                    let lbl = if english {
                        other.label_en
                    } else {
                        other.label_zh
                    };
                    let msg = if english {
                        format!("Shortcut `{binding}` is already used by \"{lbl}\"")
                    } else {
                        format!("快捷键 `{binding}` 已被「{lbl}」占用")
                    };
                    self.shortcut_notice = Some((FeedbackTone::Warning, msg));
                } else if canvas_conflict {
                    let msg = if english {
                        format!("Shortcut `{binding}` is reserved by the editor canvas")
                    } else {
                        format!("快捷键 `{binding}` 为编辑画布内置键位")
                    };
                    self.shortcut_notice = Some((FeedbackTone::Warning, msg));
                } else {
                    self.prefs.shortcuts.insert(target_id, binding.clone());
                    self.persist_prefs();
                    super::apply_custom_shortcuts(&self.prefs.shortcuts, cx);
                    let msg = if english {
                        format!("Updated shortcut to `{binding}`")
                    } else {
                        format!("已更新快捷键为 `{binding}`")
                    };
                    self.shortcut_notice = Some((FeedbackTone::Success, msg));
                    self.recording_shortcut_id = None;
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if matches!(self.overlay, OverlayKind::CommandPalette) {
            let rows = self.build_command_palette_rows(cx);
            let count = rows.len();
            match ev.keystroke.key.as_str() {
                "escape" => {
                    self.overlay = OverlayKind::None;
                    self.focus_tab(self.active_tab, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
                "up" if count > 0 => {
                    self.cmd_palette_selected = if self.cmd_palette_selected == 0 {
                        count - 1
                    } else {
                        self.cmd_palette_selected - 1
                    };
                    self.cmd_palette_scroll
                        .scroll_to_item(self.cmd_palette_selected);
                    cx.stop_propagation();
                    cx.notify();
                }
                "down" if count > 0 => {
                    self.cmd_palette_selected = (self.cmd_palette_selected + 1) % count;
                    self.cmd_palette_scroll
                        .scroll_to_item(self.cmd_palette_selected);
                    cx.stop_propagation();
                    cx.notify();
                }
                "enter" => {
                    let idx = self.cmd_palette_selected.min(count.saturating_sub(1));
                    if let Some((_, _, cb)) = rows.into_iter().nth(idx) {
                        cx.stop_propagation();
                        cb(window, cx);
                    }
                }
                _ => {}
            }
            return;
        }

        if Self::is_blocking_overlay(&self.overlay) {
            if ev.keystroke.key == "escape" {
                step_escape_overlay(
                    &mut self.overlay,
                    &mut self.recording_shortcut_id,
                    &mut self.open_font_picker,
                );
                if self.overlay == OverlayKind::None {
                    self.focus_tab(self.active_tab, window, cx);
                }
                cx.stop_propagation();
                cx.notify();
            } else if !self.any_modal_input_focused(window, cx) {
                cx.stop_propagation();
            }
        } else if ev.keystroke.key == "escape" {
            let handled = if step_escape_overlay(
                &mut self.overlay,
                &mut self.recording_shortcut_id,
                &mut self.open_font_picker,
            ) {
                if self.overlay == OverlayKind::None {
                    self.focus_tab(self.active_tab, window, cx);
                }
                true
            } else if self.find.open {
                self.find.open = false;
                if let Some(t) = self.tabs.get(self.active_tab) {
                    t.writer.update(cx, |v, cx| {
                        v.clear_search_highlights(cx);
                        v.focus(window, cx);
                    });
                }
                true
            } else if self.toc_narrow_open {
                self.toc_narrow_open = false;
                true
            } else {
                false
            };
            if handled {
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn is_blocking_overlay(overlay: &OverlayKind) -> bool {
        matches!(
            overlay,
            OverlayKind::CommandPalette
                | OverlayKind::ShortcutsHelp
                | OverlayKind::Settings(_)
                | OverlayKind::Export
                | OverlayKind::LinkDialog
                | OverlayKind::Lightbox(_)
                | OverlayKind::CloseConfirm { .. }
                | OverlayKind::ExitConfirm
                | OverlayKind::ConflictDialog { .. }
        )
    }

    fn any_modal_input_focused(&self, window: &Window, cx: &App) -> bool {
        let inputs = [
            &self.cmd_palette_input,
            &self.exp_title_input,
            &self.exp_subtitle_input,
            &self.exp_author_input,
            &self.exp_date_input,
            &self.font_search_input,
            &self.set_assets_input,
            &self.link_input,
        ];
        inputs
            .iter()
            .any(|inp| inp.read(cx).focus_handle(cx).is_focused(window))
    }
}

fn encode_file_url(path: &Path) -> String {
    let raw = display_path(path).replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 16);
    for (idx, b) in raw.bytes().enumerate() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~')
            || (b == b':' && idx == 1);
        if keep {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("file:///{}", encoded.trim_start_matches('/'))
}

fn default_user_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .map(|h| {
            let docs = h.join("Documents");
            if docs.is_dir() { docs } else { h }
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_theme(window, cx);
        if self.export_inputs_dirty {
            self.export_inputs_dirty = false;
            self.sync_export_inputs(window, cx);
        }
        if self.link_input_needs_focus {
            self.link_input_needs_focus = false;
            Self::focus_input(&self.link_input, window, cx);
        }
        let pal = self.current_palette(window);
        let lang = self.prefs.language;
        let english = lang.is_english();
        let ui_font = resolve_ui_font(&self.prefs.ui_font, cx);

        let active_tab_ref = self.tabs.get(self.active_tab);
        let active_dirty = active_tab_ref.is_some_and(|t| t.is_dirty(cx));
        let active_title = active_tab_ref.map_or_else(|| "MarkType".into(), |t| t.title.clone());
        let active_path_disp = active_tab_ref
            .and_then(|t| t.path.as_deref())
            .map(display_path)
            .unwrap_or_else(|| active_title.clone());

        let (
            active_mode,
            line_col,
            para_focus,
            typewriter,
            toc_headings,
            active_heading,
            read_only,
            doc_stats,
        ) = if let Some(tab) = active_tab_ref {
            let c = tab.writer.read(cx);
            let (lc, _, _, _) = c.status_metrics();
            let headings = c.outline_headings();
            let active_heading = resolve_active_toc_heading(&headings, c.active_outline_pos());
            let (stats, _) = c.document_stats_and_crlf();
            (
                c.view_mode(),
                lc,
                c.paragraph_focus,
                c.typewriter,
                headings,
                active_heading,
                c.read_only,
                stats,
            )
        } else {
            (
                ViewMode::LivePreview,
                (1, 1),
                false,
                false,
                Vec::new(),
                None,
                false,
                DocumentStats::default(),
            )
        };

        let vp_size = window.viewport_size();
        let vp_w = f32::from(vp_size.width);
        let vp_h = f32::from(vp_size.height);
        let ui_sz = f32::from(self.prefs.ui_scale) + 0.5;
        let right_w = vp_w - if self.sidebar_open { 252.0 } else { 0.0 };
        let bar_w = if cfg!(target_os = "macos") {
            right_w.max(240.0)
        } else {
            (right_w - 108.0).max(240.0)
        };
        let show_inline_tabs = self.prefs.multi_tab || self.tabs.len() >= 2;
        let canvas_w = right_w;
        let wide_canvas = canvas_w >= 1040.0;
        let has_headings = !toc_headings.is_empty();
        let wide_toc_open = has_headings && wide_canvas && self.toc_pinned;
        let toc_open = wide_toc_open || (has_headings && !wide_canvas && self.toc_narrow_open);

        let menu_open = self.overlay == OverlayKind::FileMenu;
        let tab_labels = self.tab_display_labels();
        let tab_count = self.tabs.len();

        let title_center: AnyElement = if show_inline_tabs {
            let mut scroll_inner = div()
                .flex()
                .items_center()
                .h_full()
                .gap(px(0.0))
                .pl(px(6.0))
                .pr(px(2.0));
            let inactive_text_rgb = mix_rgb(pal.ink, pal.muted, 0.65);

            for (idx, tab) in self.tabs.iter().enumerate() {
                let active = idx == self.active_tab;
                let dirty = tab.is_dirty(cx);
                let tab_ro = tab.writer.read(cx).read_only;
                let hovered = self.hovered_tab == Some(tab.id);
                let next_active_or_hovered = self.tabs.get(idx + 1).is_some_and(|nt| {
                    (idx + 1 == self.active_tab) || (self.hovered_tab == Some(nt.id))
                });
                let tab_id = tab.id;
                let title = tab_labels
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| tab.title.clone());
                let tooltip = tab
                    .path
                    .as_deref()
                    .map(display_path)
                    .unwrap_or_else(|| tab.title.clone());

                let mut tab_pill = div()
                    .id(("tab-pill", tab_id))
                    .relative()
                    .h_full()
                    .min_w(px(116.0))
                    .max_w(px(216.0))
                    .flex_shrink_0()
                    .pl(px(14.0))
                    .pr(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .when(!active && hovered, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(4.0))
                                .right(px(4.0))
                                .top(px(6.0))
                                .bottom(px(6.0))
                                .rounded(px(6.0))
                                .bg(Palette::hsla_alpha(
                                    pal.ink,
                                    if pal.dark { 0.055 } else { 0.032 },
                                )),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(14.0))
                                .right(px(14.0))
                                .bottom_0()
                                .h(px(2.0))
                                .rounded_t(px(2.0))
                                .bg(Palette::hsla_alpha(
                                    pal.ink,
                                    if pal.dark { 0.18 } else { 0.12 },
                                )),
                        )
                    })
                    .when(active, |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(14.0))
                                .right(px(14.0))
                                .bottom_0()
                                .h(px(2.0))
                                .rounded_t(px(2.0))
                                .bg(rgb(pal.accent)),
                        )
                    })
                    .on_hover(cx.listener(move |wb, is_hovered: &bool, _, cx| {
                        let next = if *is_hovered {
                            Some(tab_id)
                        } else if wb.hovered_tab == Some(tab_id) {
                            None
                        } else {
                            wb.hovered_tab
                        };
                        if next != wb.hovered_tab {
                            wb.hovered_tab = next;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |wb, _, window, cx| {
                            cx.stop_propagation();
                            wb.switch_to_tab(idx, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |wb, _, window, cx| {
                            cx.stop_propagation();
                            wb.close_tab_request(idx, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            wb.overlay = OverlayKind::TabContextMenu {
                                tab_idx: idx,
                                anchor: ev.position,
                            };
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id(("tab-activate", tab_id))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .tooltip(move |w, c| {
                                gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                                    .build(w, c)
                            })
                            .when(tab_ro, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(Palette::hsla_alpha(pal.muted, 0.8))
                                        .child(icon("lock").with_size(px(12.0))),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(ui_sz))
                                    .font_weight(if active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if active || hovered {
                                        pal.ink
                                    } else {
                                        inactive_text_rgb
                                    }))
                                    .child(title),
                            ),
                    );

                let trailing: AnyElement = if dirty && !hovered {
                    div()
                        .id(("tab-dirty", tab_id))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |wb, _, window, cx| {
                                cx.stop_propagation();
                                wb.close_tab_request(idx, window, cx);
                            }),
                        )
                        .child(div().size(px(6.0)).rounded_full().bg(rgb(pal.accent)))
                        .into_any_element()
                } else if active || hovered {
                    Button::new(("tab-x", tab_id))
                        .ghost()
                        .size(px(18.0))
                        .p(px(0.0))
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .text_color(Palette::hsla_alpha(pal.muted, 0.72))
                        .hover(move |s| {
                            s.bg(Palette::hsla_alpha(
                                pal.ink,
                                if pal.dark { 0.11 } else { 0.07 },
                            ))
                            .text_color(rgb(pal.ink))
                        })
                        .tooltip(tr(lang, "tabs.close_tab"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |wb, _, window, cx| {
                            wb.close_tab_request(idx, window, cx);
                        }))
                        .child(icon("close").with_size(px(11.0)))
                        .into_any_element()
                } else {
                    div()
                        .w(px(18.0))
                        .h(px(18.0))
                        .flex_shrink_0()
                        .into_any_element()
                };
                tab_pill = tab_pill.child(trailing);
                scroll_inner = scroll_inner.child(tab_pill);
                if idx + 1 < tab_count {
                    let show_sep = !active && !hovered && !next_active_or_hovered;
                    scroll_inner =
                        scroll_inner.child(div().w(px(1.0)).h(px(14.0)).flex_shrink_0().bg(
                            if show_sep {
                                Palette::hsla_alpha(pal.edge(), 0.35)
                            } else {
                                transparent_black()
                            },
                        ));
                }
            }

            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .child(
                    div()
                        .id("tabs-scroll")
                        .occlude()
                        .flex_initial()
                        .min_w_0()
                        .h_full()
                        .overflow_x_scroll()
                        .track_scroll(&self.tab_scroll)
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_scroll(cx.listener(|wb, ev: &ScrollEvent, _, cx| {
                            let delta = ev.delta.pixel_delta(px(28.0));
                            let dx = if f32::from(delta.x).abs() > 0.1 {
                                delta.x
                            } else {
                                delta.y
                            };
                            if f32::from(dx).abs() > 0.1 {
                                let cur = wb.tab_scroll.offset();
                                let max_x = f32::from(wb.tab_scroll.max_offset().x).max(0.0);
                                let next_x = (f32::from(cur.x) + f32::from(dx)).clamp(-max_x, 0.0);
                                wb.tab_scroll.set_offset(point(px(next_x), cur.y));
                                cx.notify();
                            }
                        }))
                        .child(scroll_inner),
                )
                .child(
                    div()
                        .occlude()
                        .flex_shrink_0()
                        .pl(px(6.0))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .child(
                            IconButton::new(
                                "tab-new-btn",
                                "plus",
                                format!(
                                    "{} ({})",
                                    tr(lang, "tabs.new_tab"),
                                    self.format_shortcut_hint("new_doc")
                                ),
                                pal,
                            )
                            .compact()
                            .quiet()
                            .on_click(cx.listener(|wb, _, window, cx| wb.new_document(window, cx))),
                        ),
                )
                .child(div().flex_1().min_w(px(16.0)).h_full())
                .into_any_element()
        } else {
            let cur_idx = self.active_tab;
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .px(px(12.0))
                .child(
                    div()
                        .id("tb-doc-title")
                        .max_w(px(460.0))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .text_size(px(ui_sz))
                        .tooltip(move |w, c| {
                            gpui_kit::component::tooltip::Tooltip::new(active_path_disp.clone())
                                .build(w, c)
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                wb.overlay = OverlayKind::TabContextMenu {
                                    tab_idx: cur_idx,
                                    anchor: ev.position,
                                };
                                cx.notify();
                            }),
                        )
                        .when(active_dirty, |d| {
                            d.child(
                                div()
                                    .w(px(6.5))
                                    .h(px(6.5))
                                    .flex_shrink_0()
                                    .rounded(px(999.0))
                                    .bg(Palette::hsla(pal.accent)),
                            )
                        })
                        .when(read_only, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgb(pal.muted))
                                    .child(icon("lock").with_size(px(12.0))),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::hsla(if active_dirty {
                                    pal.ink
                                } else {
                                    pal.muted
                                }))
                                .child(active_title),
                        ),
                )
                .into_any_element()
        };

        // Right-pane 40px TitleBar: folder tabs + `+` + drag region + subtle `| v` switcher
        let mut bar_row = div()
            .w(px(bar_w))
            .max_w(px(bar_w))
            .h_full()
            .overflow_hidden()
            .flex()
            .items_center();

        if !self.sidebar_open {
            bar_row = bar_row.child(
                div()
                    .occlude()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .pl(px(8.0))
                    .pr(px(4.0))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .child(
                        IconButton::new(
                            "tb-app-menu",
                            "menu",
                            tr(lang, "chrome.menu_tooltip"),
                            pal,
                        )
                        .compact()
                        .quiet()
                        .active(menu_open)
                        .on_click(cx.listener(|wb, _, _, cx| {
                            wb.overlay = if wb.overlay == OverlayKind::FileMenu {
                                OverlayKind::None
                            } else {
                                OverlayKind::FileMenu
                            };
                            cx.notify();
                        })),
                    )
                    .child(
                        IconButton::new(
                            "tb-sidebar",
                            "sidebar",
                            format!(
                                "{} ({})",
                                tr(lang, "menu.toggle_sidebar"),
                                self.format_shortcut_hint("toggle_sidebar")
                            ),
                            pal,
                        )
                        .compact()
                        .quiet()
                        .on_click(cx.listener(|wb, _, _, cx| {
                            wb.sidebar_open = true;
                            cx.notify();
                        })),
                    ),
            );
        } else {
            bar_row = bar_row.pl(px(4.0));
        }

        let mut title_bar = TitleBar::new().h(px(42.0)).pl_0().bg(rgb(pal.paper));
        if show_inline_tabs {
            title_bar = title_bar
                .border_b_1()
                .border_color(Palette::hsla_alpha(pal.edge(), 0.50));
        } else {
            title_bar = title_bar.border_b_0();
        }
        let title_bar = title_bar.child(
            bar_row.child(title_center).child(
                div()
                    .occlude()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .pl(px(4.0))
                    .pr(px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .bg(Palette::hsla_alpha(pal.border, 0.7)),
                    )
                    .child(
                        IconButton::new("tab-list-btn", "chevron", tr(lang, "tabs.tab_list"), pal)
                            .compact()
                            .quiet()
                            .active(self.overlay == OverlayKind::TabListMenu)
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.overlay = if wb.overlay == OverlayKind::TabListMenu {
                                    OverlayKind::None
                                } else {
                                    OverlayKind::TabListMenu
                                };
                                cx.notify();
                            })),
                    ),
            ),
        );

        // Full-height Sidebar + Center Canvas + Docked/Floating TOC
        let active_writer = self.tabs.get(self.active_tab).map(|t| t.writer.clone());
        let active_file_path = self.tabs.get(self.active_tab).and_then(|t| t.path.clone());
        let filter_text = self.sidebar_filter_input.read(cx).value().to_string();

        let open_tabs = self.build_open_tab_summaries(cx);
        let sidebar_el = if self.sidebar_open {
            let ent_menu = cx.entity();
            let ent_sb = cx.entity();
            let ent_sec_open = cx.entity();
            let ent_sec_folder = cx.entity();
            let ent_sec_recent = cx.entity();
            let ent_new_doc = cx.entity();
            let ent_folder = cx.entity();
            let ent_refresh = cx.entity();
            let ent_new_file = cx.entity();
            let ent_entry = cx.entity();
            let ent_sw = cx.entity();
            let ent_cl = cx.entity();
            Some(render_sidebar(
                SidebarProps {
                    lang,
                    palette: pal,
                    ui_font_size: ui_sz,
                    open_tabs: &open_tabs,
                    recent_paths: &self.recent_paths,
                    folder_root: self.folder_root.as_deref(),
                    entries: &self.folder_entries,
                    active_file: active_file_path.as_deref(),
                    filter_input: &self.sidebar_filter_input,
                    filter_text: &filter_text,
                    scroll_handle: &self.sidebar_scroll,
                    open_docs_expanded: self.sidebar_open_docs_expanded,
                    folder_expanded: self.sidebar_folder_expanded,
                    recent_expanded: self.sidebar_recent_expanded,
                    menu_open,
                    menu_shortcut_hint: String::new(),
                    sidebar_shortcut_hint: self.format_shortcut_hint("toggle_sidebar"),
                },
                SidebarCallbacks {
                    on_toggle_menu: Rc::new(move |_, cx| {
                        ent_menu.update(cx, |wb, cx| {
                            wb.overlay = if wb.overlay == OverlayKind::FileMenu {
                                OverlayKind::None
                            } else {
                                OverlayKind::FileMenu
                            };
                            cx.notify();
                        });
                    }),
                    on_toggle_sidebar: Rc::new(move |_, cx| {
                        ent_sb.update(cx, |wb, cx| {
                            wb.sidebar_open = !wb.sidebar_open;
                            cx.notify();
                        });
                    }),
                    on_toggle_open_docs: Rc::new(move |_, cx| {
                        ent_sec_open.update(cx, |wb, cx| {
                            wb.sidebar_open_docs_expanded = !wb.sidebar_open_docs_expanded;
                            cx.notify();
                        });
                    }),
                    on_toggle_folder: Rc::new(move |_, cx| {
                        ent_sec_folder.update(cx, |wb, cx| {
                            wb.sidebar_folder_expanded = !wb.sidebar_folder_expanded;
                            cx.notify();
                        });
                    }),
                    on_toggle_recent: Rc::new(move |_, cx| {
                        ent_sec_recent.update(cx, |wb, cx| {
                            wb.sidebar_recent_expanded = !wb.sidebar_recent_expanded;
                            cx.notify();
                        });
                    }),
                    on_new_doc: Rc::new(move |w, cx| {
                        ent_new_doc.update(cx, |wb, cx| wb.new_document(w, cx));
                    }),
                    on_switch_doc_tab: Rc::new(move |idx, w, cx| {
                        ent_sw.update(cx, |wb, cx| wb.switch_to_tab(idx, w, cx));
                    }),
                    on_close_doc_tab: Rc::new(move |idx, w, cx| {
                        ent_cl.update(cx, |wb, cx| wb.close_tab_request(idx, w, cx));
                    }),
                    on_open_folder: Rc::new(move |w, cx| {
                        ent_folder.update(cx, |wb, cx| wb.prompt_open_folder(w, cx))
                    }),
                    on_refresh_folder: Rc::new(move |_, cx| {
                        ent_refresh.update(cx, |wb, cx| {
                            if let Some(root) = &wb.folder_root {
                                wb.folder_entries = scan_workspace_folder(root);
                            }
                            cx.notify();
                        });
                    }),
                    on_new_file: Rc::new(move |w, cx| {
                        ent_new_file.update(cx, |wb, cx| wb.create_new_file_in_folder(w, cx));
                    }),
                    on_open_entry: Rc::new(move |p, w, cx| {
                        ent_entry.update(cx, |wb, cx| {
                            if let Err(err) = wb.open_file_sync(&p, false, w, cx) {
                                wb.show_toast(FeedbackTone::Error, err, cx);
                            }
                            cx.notify();
                        });
                    }),
                },
            ))
        } else {
            None
        };

        let mut center_row = div().flex_1().min_h_0().w_full().flex();
        if wide_toc_open {
            center_row = center_row.child(
                div()
                    .id("toc-inline")
                    .w(px(228.0))
                    .flex_shrink_0()
                    .h_full()
                    .bg(rgb(pal.paper))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .pt(px(10.0))
                            .px(px(12.0))
                            .pb(px(4.0))
                            .flex()
                            .items_center()
                            .child(
                                IconButton::new(
                                    "toc-collapse",
                                    "chevrons-left",
                                    format!(
                                        "{} ({})",
                                        tr(lang, "toc.collapse"),
                                        format_shortcut_display("ctrl-shift-l")
                                    ),
                                    pal,
                                )
                                .compact()
                                .quiet()
                                .on_click(cx.listener(
                                    move |wb, _, _, cx| {
                                        wb.toggle_toc(wide_canvas, cx);
                                    },
                                )),
                            ),
                    )
                    .child(self.render_toc_tree(&toc_headings, active_heading, pal, false, cx)),
            );
        }

        let mut editor_pane = div().relative().flex_1().min_w_0().h_full();
        if let Some(writer) = active_writer {
            editor_pane = editor_pane.child(writer);
        }
        if has_headings && !wide_toc_open {
            let show_card = self.toc_hover || self.toc_narrow_open;
            let fp = pal.floating();
            let card_max_h = (vp_h - 140.0).clamp(180.0, 480.0);
            editor_pane = editor_pane.child(
                div()
                    .id("toc-float-zone")
                    .absolute()
                    .top(px(10.0))
                    .left(px(12.0))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(6.0))
                    .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                        if wb.toc_hover != *hovered {
                            wb.toc_hover = *hovered;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .p(px(2.0))
                            .rounded(px(8.0))
                            .bg(Palette::hsla_alpha(fp.paper, 0.92))
                            .border_1()
                            .border_color(Palette::hsla_alpha(fp.border, 0.7))
                            .shadow_sm()
                            .child(
                                IconButton::new(
                                    "toc-trigger",
                                    "outline",
                                    format!(
                                        "{} ({})",
                                        tr(lang, "toc.expand"),
                                        format_shortcut_display("ctrl-shift-l")
                                    ),
                                    pal,
                                )
                                .compact()
                                .quiet()
                                .active(self.toc_narrow_open)
                                .on_click(cx.listener(
                                    move |wb, _, _, cx| {
                                        wb.toggle_toc(wide_canvas, cx);
                                    },
                                )),
                            ),
                    )
                    .when(show_card, |d| {
                        d.child(
                            div()
                                .id("toc-peek-card")
                                .w(px(264.0))
                                .max_h(px(card_max_h))
                                .rounded(px(12.0))
                                .bg(rgb(fp.paper))
                                .border_1()
                                .border_color(Palette::hsla_alpha(fp.border, 0.9))
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .h(px(36.0))
                                        .px(px(12.0))
                                        .border_b_1()
                                        .border_color(Palette::hsla_alpha(fp.border, 0.55))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(ui_sz - 0.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(fp.muted))
                                                .child(tr(lang, "toc.title")),
                                        ),
                                )
                                .child(self.render_toc_tree(
                                    &toc_headings,
                                    active_heading,
                                    fp,
                                    !wide_canvas,
                                    cx,
                                )),
                        )
                    }),
            );
        }

        if self.find.open {
            let ent = cx.entity();
            let ent_w = ent.clone();
            let ent_r = ent.clone();
            let ent_s = ent.clone();
            let ent_p = ent.clone();
            let ent_n = ent.clone();
            let ent_r1 = ent.clone();
            let ent_ra = ent.clone();
            let ent_cl = ent.clone();
            editor_pane = editor_pane.child(div().absolute().top(px(10.0)).right(px(16.0)).child(
                render_find_bar(
                    &self.find,
                    lang,
                    pal,
                    read_only,
                    &self.find_query_input,
                    &self.find_replace_input,
                    Rc::new(move |_, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.find.options.case_sensitive = !wb.find.options.case_sensitive;
                            wb.refresh_find_matches(cx);
                        });
                    }),
                    Rc::new(move |_, cx| {
                        ent_w.update(cx, |wb, cx| {
                            wb.find.options.whole_word = !wb.find.options.whole_word;
                            wb.refresh_find_matches(cx);
                        });
                    }),
                    Rc::new(move |_, cx| {
                        ent_r.update(cx, |wb, cx| {
                            wb.find.options.regex = !wb.find.options.regex;
                            wb.refresh_find_matches(cx);
                        });
                    }),
                    Rc::new(move |_, cx| {
                        ent_s.update(cx, |wb, cx| {
                            if wb.find.scope.is_some() {
                                wb.find.scope = None;
                            } else if let Some(t) = wb.tabs.get(wb.active_tab) {
                                let w = t.writer.read(cx);
                                if w.uses_prose_canvas() {
                                    let s = w.prose.selection();
                                    if !s.empty() {
                                        wb.find.scope =
                                            Some((w.prose.revision(), true, s.from()..s.to()));
                                    }
                                } else {
                                    let r = w.editor.selection().range();
                                    if !r.is_empty() {
                                        wb.find.scope =
                                            Some((w.editor.document.revision(), false, r));
                                    }
                                }
                            }
                            wb.refresh_find_matches(cx);
                        });
                    }),
                    Rc::new(move |_, cx| ent_p.update(cx, |wb, cx| wb.step_find_match(false, cx))),
                    Rc::new(move |_, cx| ent_n.update(cx, |wb, cx| wb.step_find_match(true, cx))),
                    Rc::new(move |_, cx| ent_r1.update(cx, |wb, cx| wb.replace_current_match(cx))),
                    Rc::new(move |_, cx| ent_ra.update(cx, |wb, cx| wb.replace_all_matches(cx))),
                    Rc::new(move |w, cx| {
                        ent_cl.update(cx, |wb, cx| {
                            wb.find.open = false;
                            if let Some(t) = wb.tabs.get(wb.active_tab) {
                                t.writer.update(cx, |v, cx| {
                                    v.clear_search_highlights(cx);
                                    v.focus(w, cx);
                                });
                            }
                            cx.notify();
                        });
                    }),
                ),
            ));
        }

        center_row = center_row.child(editor_pane);

        // Right-pane 34px bottom bar
        let source_active = active_mode == ViewMode::Source;
        let reading_active = active_mode == ViewMode::Reading;
        let ft_sz = ui_sz - 0.5;
        let neutral_active_bg = Palette::hsla_alpha(pal.ink, if pal.dark { 0.11 } else { 0.065 });
        let word_label = format!(
            "{} {}  ·  {}",
            doc_stats.words,
            tr(lang, "chrome.words_unit"),
            tr_count(lang, "chrome.read_time_min", doc_stats.read_minutes)
        );
        let word_tooltip = if english {
            format!(
                "{} words ({} CJK, {} Latin)\n{} chars (no spaces)\n~{} min read",
                doc_stats.words,
                doc_stats.cjk_chars,
                doc_stats.latin_words,
                doc_stats.chars_no_space,
                doc_stats.read_minutes
            )
        } else {
            format!(
                "总字数 {}（中文 {} 字，英文 {} 词）\n不含空格字符 {}\n预计阅读 {} 分钟",
                doc_stats.words,
                doc_stats.cjk_chars,
                doc_stats.latin_words,
                doc_stats.chars_no_space,
                doc_stats.read_minutes
            )
        };
        let status_notice: Option<(String, u32)> = if active_tab_ref.is_some_and(|t| t.conflict) {
            Some((tr(lang, "status.conflict"), pal.danger))
        } else if read_only {
            Some((tr(lang, "status.readonly"), pal.muted))
        } else if active_dirty {
            let lbl = if active_tab_ref.is_some_and(|t| t.recovered) {
                tr(lang, "status.backed_up")
            } else {
                tr(lang, "status.unsaved")
            };
            Some((lbl, pal.accent))
        } else {
            None
        };

        let mut footer_left = div().flex().items_center().gap(px(4.0)).child(
            Button::new("ft-toc-btn")
                .ghost()
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if toc_open {
                    neutral_active_bg
                } else {
                    transparent_black()
                })
                .text_color(Palette::hsla(if toc_open && has_headings {
                    pal.ink
                } else {
                    pal.muted
                }))
                .tooltip(if has_headings {
                    format!(
                        "{} ({})",
                        tr(lang, "toc.title"),
                        format_shortcut_display("ctrl-shift-l")
                    )
                } else {
                    tr(lang, "toc.needs_heading")
                })
                .when(has_headings, |b| {
                    b.on_click(cx.listener(move |wb, _, _, cx| {
                        wb.toggle_toc(wide_canvas, cx);
                    }))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(ft_sz))
                        .font_weight(if toc_open && has_headings {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(icon("outline").with_size(px(14.0)))
                        .child(tr(lang, "toc.title")),
                ),
        );
        if !read_only {
            footer_left = footer_left.child(
                Button::new("ft-source-btn")
                    .ghost()
                    .h(px(24.0))
                    .px(px(9.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .bg(if source_active {
                        neutral_active_bg
                    } else {
                        transparent_black()
                    })
                    .text_color(Palette::hsla(if source_active {
                        pal.ink
                    } else {
                        pal.muted
                    }))
                    .tooltip(format!(
                        "{} ({})",
                        tr(lang, "chrome.source_tooltip"),
                        self.format_shortcut_hint("toggle_source")
                    ))
                    .on_click(cx.listener(move |wb, _, _, cx| {
                        let next = if source_active {
                            ViewMode::LivePreview
                        } else {
                            ViewMode::Source
                        };
                        wb.toggle_view_mode(next, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(ft_sz))
                            .font_weight(if source_active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(icon("code").with_size(px(14.0)))
                            .child(tr(lang, "chrome.source_short")),
                    ),
            );
        }
        if para_focus {
            footer_left = footer_left.child(
                Button::new("ft-focus-chip")
                    .ghost()
                    .h(px(22.0))
                    .px(px(7.0))
                    .rounded(px(5.0))
                    .bg(Palette::hsla(pal.surface))
                    .text_color(Palette::hsla(pal.muted))
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.toggle_paragraph_focus_pref(cx);
                        cx.notify();
                    }))
                    .child(div().text_size(px(ft_sz - 0.5)).child(if english {
                        "Focus"
                    } else {
                        "段落聚焦"
                    })),
            );
        }
        if typewriter {
            footer_left = footer_left.child(
                Button::new("ft-typewriter-chip")
                    .ghost()
                    .h(px(22.0))
                    .px(px(7.0))
                    .rounded(px(5.0))
                    .bg(Palette::hsla(pal.surface))
                    .text_color(Palette::hsla(pal.muted))
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.toggle_typewriter_pref(cx);
                        cx.notify();
                    }))
                    .child(div().text_size(px(ft_sz - 0.5)).child(if english {
                        "Typewriter"
                    } else {
                        "打字机"
                    })),
            );
        }

        let mut footer_right = div().flex().items_center().gap(px(6.0));
        if let Some((lbl, dot)) = status_notice {
            footer_right = footer_right.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(ft_sz))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded(px(999.0))
                            .bg(Palette::hsla(dot)),
                    )
                    .child(lbl),
            );
        }
        footer_right = footer_right.child(
            Button::new("ft-reading-btn")
                .ghost()
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if reading_active {
                    neutral_active_bg
                } else {
                    transparent_black()
                })
                .text_color(Palette::hsla(if reading_active {
                    pal.ink
                } else {
                    pal.muted
                }))
                .tooltip(format!(
                    "{} ({})",
                    tr(
                        lang,
                        if reading_active {
                            "chrome.switch_to_edit"
                        } else {
                            "chrome.switch_to_reading"
                        }
                    ),
                    format_shortcut_display("ctrl-shift-r")
                ))
                .on_click(cx.listener(|wb, _, _, cx| {
                    wb.toggle_reading_mode(cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .text_size(px(ft_sz))
                        .font_weight(if reading_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(
                            icon(if reading_active { "edit" } else { "read" }).with_size(px(13.5)),
                        )
                        .child(tr(
                            lang,
                            if reading_active {
                                "chrome.editing_short"
                            } else {
                                "chrome.reading_short"
                            },
                        )),
                ),
        );
        footer_right = footer_right
            .child(
                div()
                    .w(px(1.0))
                    .h(px(12.0))
                    .bg(Palette::hsla_alpha(pal.edge(), 0.55)),
            )
            .child(
                Button::new("footer-word-stats")
                    .ghost()
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .text_color(Palette::hsla(pal.muted))
                    .tooltip(word_tooltip)
                    .child(div().text_size(px(ft_sz)).child(word_label)),
            );
        if source_active && !read_only {
            footer_right = footer_right.child(
                div()
                    .text_size(px(ft_sz))
                    .text_color(Palette::hsla(pal.muted))
                    .child(format!("Ln {}, Col {}", line_col.0, line_col.1)),
            );
        }

        let status_bar = div()
            .h(px(34.0))
            .w_full()
            .px(px(14.0))
            .bg(rgb(pal.paper))
            .border_t_1()
            .border_color(Palette::hsla_alpha(pal.edge(), 0.42))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(ft_sz))
            .text_color(Palette::hsla(pal.muted))
            .child(footer_left)
            .child(footer_right);

        let blocking_modal = Self::is_blocking_overlay(&self.overlay);
        let is_palette = matches!(self.overlay, OverlayKind::CommandPalette);
        let is_settings = matches!(self.overlay, OverlayKind::Settings(_));
        let entered_non_palette_modal =
            blocking_modal && !is_palette && (!self.modal_was_open || self.modal_was_palette);
        if is_settings && !self.modal_was_settings {
            invalidate_custom_theme_cache();
            self.cached_custom_themes_dark = None;
        }
        if blocking_modal != self.modal_was_open {
            self.modal_was_open = blocking_modal;
            for t in &self.tabs {
                t.writer.update(cx, |v, cx| {
                    v.set_input_blocked(blocking_modal, cx);
                });
            }
            if !blocking_modal && !self.find.open {
                self.focus_tab(self.active_tab, window, cx);
            }
        }
        if entered_non_palette_modal {
            window.focus(&self.wb_focus, cx);
        }
        self.modal_was_palette = is_palette;
        self.modal_was_settings = is_settings;

        let mut root = div()
            .id("marktype-workbench")
            .relative()
            .size_full()
            .bg(Palette::hsla(pal.paper))
            .text_color(Palette::hsla(pal.ink))
            .font_family(ui_font)
            .track_focus(&self.wb_focus)
            .key_context(if blocking_modal {
                "MarkTypeModal"
            } else {
                "MarkType"
            })
            .capture_key_down(cx.listener(Self::capture_modal_key_down))
            .on_drop(cx.listener(|wb, paths: &ExternalPaths, window, cx| {
                if !Self::is_blocking_overlay(&wb.overlay) {
                    wb.open_external_paths(paths.paths().to_vec(), window, cx);
                }
            }))
            .on_action(cx.listener(|wb, _: &super::NewDocument, window, cx| {
                wb.new_document(window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::OpenDocument, window, cx| {
                wb.prompt_open_file(window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::OpenFolder, window, cx| {
                wb.prompt_open_folder(window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::SaveDocument, window, cx| {
                wb.save_active_tab(window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::SaveAsDocument, window, cx| {
                wb.save_tab_at(wb.active_tab, true, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::SaveAllDocuments, window, cx| {
                wb.save_all_tabs(window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::CloseDocument, window, cx| {
                wb.close_tab_request(wb.active_tab, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::NextDocument, window, cx| {
                if wb.tabs.len() > 1 {
                    let next = (wb.active_tab + 1) % wb.tabs.len();
                    wb.switch_to_tab(next, window, cx);
                }
            }))
            .on_action(cx.listener(|wb, _: &super::PreviousDocument, window, cx| {
                if wb.tabs.len() > 1 {
                    let prev = if wb.active_tab == 0 {
                        wb.tabs.len() - 1
                    } else {
                        wb.active_tab - 1
                    };
                    wb.switch_to_tab(prev, window, cx);
                }
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab1, window, cx| {
                wb.switch_to_tab(0, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab2, window, cx| {
                wb.switch_to_tab(1, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab3, window, cx| {
                wb.switch_to_tab(2, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab4, window, cx| {
                wb.switch_to_tab(3, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab5, window, cx| {
                wb.switch_to_tab(4, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab6, window, cx| {
                wb.switch_to_tab(5, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab7, window, cx| {
                wb.switch_to_tab(6, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateTab8, window, cx| {
                wb.switch_to_tab(7, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ActivateLastTab, window, cx| {
                if let Some(last) = wb.tabs.len().checked_sub(1) {
                    wb.switch_to_tab(last, window, cx);
                }
            }))
            .on_action(cx.listener(|wb, _: &super::ToggleSidebar, _, cx| {
                wb.sidebar_open = !wb.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(move |wb, _: &super::ToggleToc, _, cx| {
                wb.toggle_toc(wide_canvas, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ToggleReadingMode, _, cx| {
                wb.toggle_reading_mode(cx);
            }))
            .on_action(cx.listener(|wb, _: &super::Search, window, cx| {
                wb.open_find(false, window, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::OpenReplace, window, cx| {
                wb.open_find(true, window, cx);
            }))
            .on_action(cx.listener(move |wb, _: &super::ToggleSource, _, cx| {
                let next = if active_mode == ViewMode::Source {
                    ViewMode::LivePreview
                } else {
                    ViewMode::Source
                };
                wb.toggle_view_mode(next, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ToggleParagraphFocus, _, cx| {
                wb.toggle_paragraph_focus_pref(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|wb, _: &super::ToggleTypewriter, _, cx| {
                wb.toggle_typewriter_pref(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|wb, _: &super::CommandPalette, window, cx| {
                wb.overlay = OverlayKind::CommandPalette;
                wb.cmd_palette_selected = 0;
                wb.cmd_palette_scroll.scroll_to_item(0);
                wb.cmd_palette_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                Self::focus_input(&wb.cmd_palette_input, window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|wb, _: &super::ShortcutsHelp, window, cx| {
                wb.overlay = OverlayKind::ShortcutsHelp;
                window.focus(&wb.wb_focus, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|wb, _: &super::OpenSettings, window, cx| {
                wb.sync_export_templates();
                wb.open_font_picker = None;
                wb.overlay = OverlayKind::Settings(SettingsTab::General);
                window.focus(&wb.wb_focus, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|wb, _: &super::ExportHtml, window, cx| {
                wb.open_export_dialog(ExportFormat::Html, cx);
                wb.sync_export_inputs(window, cx);
                window.focus(&wb.wb_focus, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::ExportTypst, window, cx| {
                wb.open_export_dialog(ExportFormat::TypstPdf, cx);
                wb.sync_export_inputs(window, cx);
                window.focus(&wb.wb_focus, cx);
            }))
            .on_action(cx.listener(|wb, _: &super::Dismiss, window, cx| {
                if step_escape_overlay(
                    &mut wb.overlay,
                    &mut wb.recording_shortcut_id,
                    &mut wb.open_font_picker,
                ) {
                    if wb.overlay == OverlayKind::None {
                        wb.focus_tab(wb.active_tab, window, cx);
                    }
                    cx.notify();
                } else if wb.find.open {
                    wb.find.open = false;
                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                        t.writer.update(cx, |v, cx| {
                            v.clear_search_highlights(cx);
                            v.focus(window, cx);
                        });
                    }
                    cx.notify();
                } else if wb.toc_narrow_open {
                    wb.toc_narrow_open = false;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|wb, _: &super::Quit, _, cx| {
                wb.request_quit(cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, _, _, cx| {
                    if matches!(
                        wb.overlay,
                        OverlayKind::FileMenu
                            | OverlayKind::TabListMenu
                            | OverlayKind::TabContextMenu { .. }
                            | OverlayKind::EditorContextMenu(_)
                    ) {
                        wb.overlay = OverlayKind::None;
                        cx.notify();
                    }
                }),
            )
            .flex()
            .flex_row()
            .when_some(sidebar_el, |d, sb| d.child(sb))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(rgb(pal.paper))
                    .child(title_bar)
                    .child(center_row)
                    .child(status_bar),
            );

        // Overlays & Modals
        root = match self.overlay.clone() {
            OverlayKind::None => root,
            OverlayKind::EditorContextMenu(pos) => {
                let ent = cx.entity();
                let active_writer = self.tabs.get(self.active_tab).map(|t| t.writer.clone());
                let (has_sel, read_only) = if let Some(w) = &active_writer {
                    let wr = w.read(cx);
                    (wr.has_selection(), wr.read_only)
                } else {
                    (false, false)
                };
                let left = f32::from(pos.x).clamp(8.0, 1200.0);
                let top = f32::from(pos.y).clamp(48.0, 820.0);
                let mut menu = UiMenu::new("editor-context-menu", pal);
                if has_sel && !read_only {
                    let ent_c = ent.clone();
                    menu = menu.item(
                        UiMenuRow::new("ctx-cut", if english { "Cut" } else { "剪切" }, pal)
                            .shortcut(self.format_shortcut_hint("cut"))
                            .on_click(move |w, cx| {
                                ent_c.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer.update(cx, |v, cx| v.cut_current_selection(w, cx));
                                    }
                                });
                            }),
                    );
                }
                if has_sel {
                    let ent_cp = ent.clone();
                    menu = menu.item(
                        UiMenuRow::new("ctx-copy", if english { "Copy" } else { "复制" }, pal)
                            .shortcut("Ctrl+C")
                            .on_click(move |w, cx| {
                                ent_cp.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer
                                            .update(cx, |v, cx| v.copy_current_selection(w, cx));
                                    }
                                });
                            }),
                    );
                }
                if !read_only {
                    let ent_p = ent.clone();
                    menu = menu.item(
                        UiMenuRow::new("ctx-paste", if english { "Paste" } else { "粘贴" }, pal)
                            .shortcut("Ctrl+V")
                            .on_click(move |w, cx| {
                                ent_p.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer.update(cx, |v, cx| {
                                            v.paste_from_clipboard(false, w, cx);
                                        });
                                    }
                                });
                            }),
                    );
                }
                let ent_sa = ent.clone();
                menu = menu.item(
                    UiMenuRow::new("ctx-all", if english { "Select All" } else { "全选" }, pal)
                        .shortcut("Ctrl+A")
                        .on_click(move |w, cx| {
                            ent_sa.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                if let Some(t) = wb.tabs.get(wb.active_tab) {
                                    t.writer.update(cx, |v, cx| v.select_all_content(w, cx));
                                }
                            });
                        }),
                );
                if !read_only {
                    let ent_up = ent.clone();
                    let ent_dn = ent;
                    menu = menu
                        .separator()
                        .item(
                            UiMenuRow::new(
                                "ctx-ins-above",
                                if english {
                                    "Insert Paragraph Above"
                                } else {
                                    "在上方插入段落"
                                },
                                pal,
                            )
                            .on_click(move |w, cx| {
                                ent_up.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer
                                            .update(cx, |v, cx| v.insert_paragraph_above(w, cx));
                                    }
                                });
                            }),
                        )
                        .item(
                            UiMenuRow::new(
                                "ctx-ins-below",
                                if english {
                                    "Insert Paragraph Below"
                                } else {
                                    "在下方插入段落"
                                },
                                pal,
                            )
                            .on_click(move |w, cx| {
                                ent_dn.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer
                                            .update(cx, |v, cx| v.insert_paragraph_below(w, cx));
                                    }
                                });
                            }),
                        );
                }
                root.child(div().absolute().top(px(top)).left(px(left)).child(menu))
            }
            OverlayKind::FileMenu => {
                let ent = cx.entity();
                let (app_icon_name, app_mode_lbl) = match self.prefs.appearance {
                    AppearanceMode::Light => (
                        IconName::Sun,
                        format!(
                            "{}: {}",
                            tr(lang, "chrome.appearance_cycle"),
                            if english { "Light" } else { "浅色" }
                        ),
                    ),
                    AppearanceMode::Dark => (
                        IconName::Moon,
                        format!(
                            "{}: {}",
                            tr(lang, "chrome.appearance_cycle"),
                            if english { "Dark" } else { "深色" }
                        ),
                    ),
                    AppearanceMode::System => (
                        IconName::Palette,
                        format!(
                            "{}: {}",
                            tr(lang, "chrome.appearance_cycle"),
                            if english { "System" } else { "跟随系统" }
                        ),
                    ),
                };
                let max_menu_h = (vp_h - 60.0).max(240.0);
                root.child(
                    div().absolute().top(px(42.0)).left(px(8.0)).child(
                        UiMenu::new("file-menu", pal)
                            .width(248.0)
                            .max_height(max_menu_h)
                            .item(
                                UiMenuRow::new("fm-new", tr(lang, "menu.new_doc"), pal)
                                    .shortcut(self.format_shortcut_hint("new_doc"))
                                    .icon(IconName::FilePlus)
                                    .on_click(move |w, cx| {
                                        ent.update(cx, |wb, cx| {
                                            wb.overlay = OverlayKind::None;
                                            wb.new_document(w, cx);
                                        });
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-open", tr(lang, "menu.open_doc"), pal)
                                    .shortcut(self.format_shortcut_hint("open_doc"))
                                    .icon(IconName::FileText)
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.overlay = OverlayKind::None;
                                                wb.prompt_open_file(w, cx);
                                            });
                                        }
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-folder", tr(lang, "menu.open_folder"), pal)
                                    .shortcut(self.format_shortcut_hint("open_folder"))
                                    .icon(IconName::FolderOpen)
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.overlay = OverlayKind::None;
                                                wb.prompt_open_folder(w, cx);
                                            });
                                        }
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-save", tr(lang, "menu.save_doc"), pal)
                                    .shortcut(self.format_shortcut_hint("save_doc"))
                                    .icon(IconName::Save)
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.overlay = OverlayKind::None;
                                                wb.save_active_tab(w, cx);
                                            });
                                        }
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-save-as", tr(lang, "menu.save_as"), pal)
                                    .shortcut(self.format_shortcut_hint("save_as"))
                                    .icon_spacer()
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.overlay = OverlayKind::None;
                                                wb.save_tab_at(wb.active_tab, true, w, cx);
                                            });
                                        }
                                    }),
                            )
                            .separator()
                            .item(
                                UiMenuRow::new("fm-exp-typ", tr(lang, "menu.export_typst"), pal)
                                    .shortcut(self.format_shortcut_hint("export_typst"))
                                    .icon(IconName::FileDown)
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.open_export_dialog(ExportFormat::TypstPdf, cx);
                                                wb.sync_export_inputs(w, cx);
                                            });
                                        }
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-exp-html", tr(lang, "menu.export_html"), pal)
                                    .shortcut(self.format_shortcut_hint("export_html"))
                                    .icon_spacer()
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.open_export_dialog(ExportFormat::Html, cx);
                                                wb.sync_export_inputs(w, cx);
                                            });
                                        }
                                    }),
                            )
                            .separator()
                            .item(
                                UiMenuRow::new("fm-find", tr(lang, "chrome.search_tooltip"), pal)
                                    .shortcut(self.format_shortcut_hint("find_replace"))
                                    .icon(IconName::Search)
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.overlay = OverlayKind::None;
                                                wb.open_find(false, w, cx);
                                            });
                                        }
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-cmd", tr(lang, "menu.command_palette"), pal)
                                    .shortcut(self.format_shortcut_hint("command_palette"))
                                    .icon_spacer()
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.overlay = OverlayKind::CommandPalette;
                                                wb.cmd_palette_input
                                                    .update(cx, |i, cx| i.set_value("", w, cx));
                                                Self::focus_input(&wb.cmd_palette_input, w, cx);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .separator()
                            .item(
                                UiMenuRow::new("fm-appearance", app_mode_lbl, pal)
                                    .icon(app_icon_name)
                                    .on_click({
                                        let ent = cx.entity();
                                        move |w, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.prefs.appearance = match wb.prefs.appearance {
                                                    AppearanceMode::Light => AppearanceMode::Dark,
                                                    AppearanceMode::Dark => AppearanceMode::System,
                                                    AppearanceMode::System => AppearanceMode::Light,
                                                };
                                                wb.persist_prefs();
                                                wb.sync_theme(w, cx);
                                                wb.overlay = OverlayKind::None;
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-settings", tr(lang, "menu.settings"), pal)
                                    .shortcut(self.format_shortcut_hint("settings"))
                                    .icon(IconName::Settings)
                                    .on_click({
                                        let ent = cx.entity();
                                        move |_, cx| {
                                            ent.update(cx, |wb, cx| {
                                                wb.sync_export_templates();
                                                wb.open_font_picker = None;
                                                wb.overlay =
                                                    OverlayKind::Settings(SettingsTab::General);
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .item(
                                UiMenuRow::new("fm-quit", tr(lang, "menu.quit"), pal)
                                    .shortcut(self.format_shortcut_hint("quit"))
                                    .icon_spacer()
                                    .on_click({
                                        let ent = cx.entity();
                                        move |_, cx| {
                                            ent.update(cx, |wb, cx| wb.request_quit(cx));
                                        }
                                    }),
                            ),
                    ),
                )
            }
            OverlayKind::TabListMenu => {
                let mut menu = UiMenu::new("tab-list-menu", pal).width(260.0);
                for (idx, summary) in open_tabs.iter().enumerate() {
                    let ent = cx.entity();
                    let label = if summary.dirty {
                        format!("{}  •", summary.label)
                    } else {
                        summary.label.clone()
                    };
                    menu = menu.item(
                        UiMenuRow::new(("tlm-item", summary.id), label, pal)
                            .active(summary.active)
                            .on_click(move |w, cx| {
                                ent.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    wb.switch_to_tab(idx, w, cx);
                                });
                            }),
                    );
                }
                let ent_clean = cx.entity();
                menu = menu.separator().item(
                    UiMenuRow::new("tlm-close-clean", tr(lang, "tabs.close_clean_tabs"), pal)
                        .on_click(move |w, cx| {
                            ent_clean.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                wb.close_clean_tabs(w, cx);
                            });
                        }),
                );
                root.child(div().absolute().top(px(42.0)).right(px(12.0)).child(menu))
            }
            OverlayKind::TabContextMenu { tab_idx, anchor } => {
                let vp = window.viewport_size();
                let left = f32::from(anchor.x).clamp(12.0, (f32::from(vp.width) - 236.0).max(12.0));
                let top = f32::from(anchor.y).clamp(38.0, (f32::from(vp.height) - 280.0).max(38.0));
                let has_path = self
                    .tabs
                    .get(tab_idx)
                    .and_then(|t| t.path.as_ref())
                    .is_some();
                let has_others = self.tabs.len() > 1;
                let has_right = tab_idx + 1 < self.tabs.len();

                let mut menu = UiMenu::new("tab-ctx-menu", pal).item(
                    UiMenuRow::new("tc-save", tr(lang, "menu.save_doc"), pal).on_click({
                        let ent = cx.entity();
                        move |w, cx| {
                            ent.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                wb.save_tab_at(tab_idx, false, w, cx);
                            });
                        }
                    }),
                );

                if has_path {
                    menu = menu
                        .item(
                            UiMenuRow::new("tc-copy", tr(lang, "tabs.copy_path"), pal).on_click({
                                let ent = cx.entity();
                                move |_, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.overlay = OverlayKind::None;
                                        if let Some(p) =
                                            wb.tabs.get(tab_idx).and_then(|t| t.path.as_deref())
                                        {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                display_path(p),
                                            ));
                                            let msg = if wb.prefs.language.is_english() {
                                                "Copied file path"
                                            } else {
                                                "已复制文件路径"
                                            };
                                            wb.show_toast(FeedbackTone::Success, msg, cx);
                                        }
                                    });
                                }
                            }),
                        )
                        .item(
                            UiMenuRow::new("tc-reveal", tr(lang, "tabs.show_in_folder"), pal)
                                .on_click({
                                    let ent = cx.entity();
                                    move |_, cx| {
                                        ent.update(cx, |wb, cx| {
                                            wb.overlay = OverlayKind::None;
                                            if let Some(p) = wb
                                                .tabs
                                                .get(tab_idx)
                                                .and_then(|t| t.path.as_ref())
                                                .cloned()
                                            {
                                                cx.reveal_path(&p);
                                            }
                                        });
                                    }
                                }),
                        )
                        .item(
                            UiMenuRow::new("tc-reload", tr(lang, "dialogs.reload_disk"), pal)
                                .on_click({
                                    let ent = cx.entity();
                                    move |_, cx| {
                                        ent.update(cx, |wb, cx| {
                                            wb.overlay = OverlayKind::None;
                                            wb.reload_tab_from_disk(tab_idx, cx);
                                        });
                                    }
                                }),
                        );
                }

                menu = menu.separator().item(
                    UiMenuRow::new("tc-close", tr(lang, "tabs.close_tab"), pal).on_click({
                        let ent = cx.entity();
                        move |w, cx| {
                            ent.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                wb.close_tab_request(tab_idx, w, cx);
                            });
                        }
                    }),
                );

                if has_others {
                    menu = menu.item(
                        UiMenuRow::new("tc-close-other", tr(lang, "tabs.close_other_tabs"), pal)
                            .on_click({
                                let ent = cx.entity();
                                move |w, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.overlay = OverlayKind::None;
                                        wb.close_other_tabs(tab_idx, w, cx);
                                    });
                                }
                            }),
                    );
                }

                if has_right {
                    menu = menu.item(
                        UiMenuRow::new("tc-close-right", tr(lang, "tabs.close_tabs_right"), pal)
                            .on_click({
                                let ent = cx.entity();
                                move |w, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.overlay = OverlayKind::None;
                                        wb.close_tabs_right(tab_idx, w, cx);
                                    });
                                }
                            }),
                    );
                }

                menu = menu.item(
                    UiMenuRow::new("tc-close-clean", tr(lang, "tabs.close_clean_tabs"), pal)
                        .on_click({
                            let ent = cx.entity();
                            move |w, cx| {
                                ent.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    wb.close_clean_tabs(w, cx);
                                });
                            }
                        }),
                );

                root.child(div().absolute().top(px(top)).left(px(left)).child(menu))
            }
            OverlayKind::CommandPalette => {
                let rows = self.build_command_palette_rows(cx);
                let sel_idx = self.cmd_palette_selected.min(rows.len().saturating_sub(1));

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
                            .cursor_pointer()
                            .when(selected, |d| d.bg(Palette::hsla(pal.accent_soft)))
                            .hover(move |s| s.bg(Palette::hsla(pal.hover)))
                            .on_click(move |_, w, cx| cb(w, cx))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .text_color(Palette::hsla(pal.ink))
                                    .child(lbl),
                            )
                            .child(UiKbd::new(hint, pal)),
                    );
                }

                let ent_d = cx.entity();
                root.child(
                    UiDialog::new("cmd-palette-dlg", tr(lang, "menu.command_palette"), pal)
                        .width(520.0)
                        .on_dismiss(move |_, cx| {
                            ent_d.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                cx.notify();
                            });
                        })
                        .child(UiTextField::new(&self.cmd_palette_input))
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .child(list)
                                .vertical_scrollbar(&self.cmd_palette_scroll),
                        ),
                )
            }
            OverlayKind::ShortcutsHelp => {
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
                root.child(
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
                            .on_click(cx.listener(
                                |wb, _, window, cx| {
                                    wb.sync_export_templates();
                                    wb.open_font_picker = None;
                                    wb.overlay = OverlayKind::Settings(SettingsTab::Shortcuts);
                                    window.focus(&wb.wb_focus, cx);
                                    cx.notify();
                                },
                            )),
                        )
                        .footer_action(
                            UiButton::new("sc-help-ok", tr(lang, "dialogs.close"), pal)
                                .tone(ButtonTone::Primary)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.overlay = OverlayKind::None;
                                    cx.notify();
                                })),
                        ),
                )
            }
            OverlayKind::Settings(stab) => {
                let ent1 = cx.entity();
                let ent2 = cx.entity();
                let ent3 = cx.entity();
                let ent4 = cx.entity();
                let ent5 = cx.entity();
                let ent6 = cx.entity();
                let ent7 = cx.entity();
                let ent8 = cx.entity();
                let ent9 = cx.entity();
                if self.preview {
                    self.cached_custom_themes.clear();
                    self.cached_custom_themes_dark = Some(pal.dark);
                } else if self.cached_custom_themes_dark != Some(pal.dark) {
                    self.cached_custom_themes = list_custom_themes(&self.app_data_dir, pal.dark);
                    self.cached_custom_themes_dark = Some(pal.dark);
                }
                let custom_themes = self.cached_custom_themes.clone();
                let ent_fp = cx.entity();
                let font_search_query = self.font_search_input.read(cx).value().to_string();
                let font_meta = FontSettingsMeta {
                    default_ui: resolve_ui_font("", cx).to_string(),
                    default_prose: resolve_prose_font("", cx).to_string(),
                    default_code: resolve_code_font("", cx).to_string(),
                    effective_ui: resolve_ui_font(&self.prefs.ui_font, cx).to_string(),
                    effective_prose: resolve_prose_font(&self.prefs.prose_font, cx).to_string(),
                    effective_code: resolve_code_font(&self.prefs.code_font, cx).to_string(),
                    ui_missing: !self.prefs.ui_font.trim().is_empty()
                        && !font_is_installed(&self.prefs.ui_font, cx),
                    prose_missing: !self.prefs.prose_font.trim().is_empty()
                        && !font_is_installed(&self.prefs.prose_font, cx),
                    code_missing: !self.prefs.code_font.trim().is_empty()
                        && !font_is_installed(&self.prefs.code_font, cx),
                    ui_choices: suggested_fonts(UI_FONT_CANDIDATES, cx),
                    prose_choices: suggested_fonts(PROSE_FONT_CANDIDATES, cx),
                    code_choices: suggested_fonts(CODE_FONT_CANDIDATES, cx),
                    all_fonts: installed_fonts(cx),
                };
                let viewport_size = window.viewport_size();
                root.child(render_settings_dialog(
                    SettingsDialogProps {
                        active_tab: stab,
                        prefs: &self.prefs,
                        palette: pal,
                        viewport_size,
                        custom_themes: &custom_themes,
                        templates: &self.export.templates,
                        recording_shortcut_id: self.recording_shortcut_id.as_deref(),
                        shortcut_notice: self.shortcut_notice.as_ref(),
                        font_meta: &font_meta,
                        open_font_picker: self.open_font_picker,
                        font_search_input: &self.font_search_input,
                        font_search_query: &font_search_query,
                        font_picker_scroll: &self.font_picker_scroll,
                        assets_input: &self.set_assets_input,
                        scroll_handle: &self.settings_scroll,
                    },
                    SettingsDialogCallbacks {
                        on_switch_tab: Rc::new(move |t, w, cx| {
                            ent1.update(cx, |wb, cx| {
                                wb.open_font_picker = None;
                                wb.recording_shortcut_id = None;
                                wb.shortcut_notice = None;
                                wb.font_search_input
                                    .update(cx, |i, cx| i.set_value("", w, cx));
                                wb.font_picker_scroll.set_offset(point(px(0.0), px(0.0)));
                                wb.settings_scroll.set_offset(point(px(0.0), px(0.0)));
                                wb.overlay = OverlayKind::Settings(t);
                                cx.notify();
                            });
                        }),
                        on_update_prefs: Rc::new(move |mutator, w, cx| {
                            ent2.update(cx, |wb, cx| {
                                let prev_lang = wb.prefs.language;
                                let prev_multi = wb.prefs.multi_tab;
                                let prev_toc_auto = wb.prefs.toc_auto_open;
                                mutator(&mut wb.prefs);
                                wb.prefs = wb.prefs.clone().clamped();
                                crate::i18n::set_language(wb.prefs.language);
                                if wb.prefs.language != prev_lang {
                                    wb.rebuild_localized_inputs(w, cx);
                                }
                                if wb.prefs.toc_auto_open != prev_toc_auto {
                                    wb.toc_pinned = wb.prefs.toc_auto_open;
                                }
                                if prev_multi && !wb.prefs.multi_tab && wb.tabs.len() > 1 {
                                    wb.close_other_tabs(wb.active_tab, w, cx);
                                }
                                wb.apply_prefs_to_tabs(cx);
                                wb.persist_prefs();
                                wb.sync_theme(w, cx);
                                cx.notify();
                            });
                        }),
                        on_toggle_font_picker: Rc::new(move |next_picker, w, cx| {
                            ent_fp.update(cx, |wb, cx| {
                                wb.open_font_picker = next_picker;
                                wb.font_search_input
                                    .update(cx, |i, cx| i.set_value("", w, cx));
                                wb.font_picker_scroll.set_offset(point(px(0.0), px(0.0)));
                                cx.notify();
                            });
                        }),
                        on_record_shortcut: Rc::new(move |id_opt, _, cx| {
                            ent3.update(cx, |wb, cx| {
                                wb.recording_shortcut_id = id_opt;
                                wb.shortcut_notice = None;
                                cx.notify();
                            });
                        }),
                        on_reset_shortcut: Rc::new(move |id, _, cx| {
                            ent7.update(cx, |wb, cx| {
                                wb.prefs.shortcuts.remove(&id);
                                wb.persist_prefs();
                                super::apply_custom_shortcuts(&wb.prefs.shortcuts, cx);
                                let msg = if wb.prefs.language.is_english() {
                                    "Restored default shortcut"
                                } else {
                                    "已恢复该项默认快捷键"
                                };
                                wb.shortcut_notice = Some((FeedbackTone::Success, msg.into()));
                                cx.notify();
                            });
                        }),
                        on_reset_shortcuts: Rc::new(move |_, cx| {
                            ent4.update(cx, |wb, cx| {
                                wb.prefs.shortcuts.clear();
                                wb.persist_prefs();
                                super::apply_custom_shortcuts(&wb.prefs.shortcuts, cx);
                                let msg = if wb.prefs.language.is_english() {
                                    "Restored all default shortcuts"
                                } else {
                                    "已恢复全部默认快捷键"
                                };
                                wb.shortcut_notice = Some((FeedbackTone::Success, msg.into()));
                                cx.notify();
                            });
                        }),
                        on_reset_defaults: Rc::new(move |w, cx| {
                            ent8.update(cx, |wb, cx| {
                                let prev_lang = wb.prefs.language;
                                wb.prefs = Preferences::default();
                                crate::i18n::set_language(wb.prefs.language);
                                if wb.prefs.language != prev_lang {
                                    wb.rebuild_localized_inputs(w, cx);
                                }
                                let assets_dir = wb.prefs.assets_subdir.clone();
                                wb.set_assets_input
                                    .update(cx, |i, cx| i.set_value(assets_dir, w, cx));
                                super::apply_custom_shortcuts(&wb.prefs.shortcuts, cx);
                                wb.apply_prefs_to_tabs(cx);
                                wb.persist_prefs();
                                wb.sync_theme(w, cx);
                                wb.sync_export_templates();
                                let msg = if wb.prefs.language.is_english() {
                                    "All settings restored to defaults"
                                } else {
                                    "已恢复全部默认设置"
                                };
                                wb.show_toast(FeedbackTone::Success, msg, cx);
                                cx.notify();
                            });
                        }),
                        on_assoc_action: Rc::new(move |register, _, cx| {
                            ent5.update(cx, |wb, cx| {
                                let res = if register {
                                    std::env::current_exe().map_err(|e| e.to_string()).and_then(
                                        |exe| {
                                            marktype_win::file_assoc::register_hkcu_associations(
                                                &exe.to_string_lossy(),
                                            )
                                        },
                                    )
                                } else {
                                    marktype_win::file_assoc::unregister_hkcu_associations()
                                };
                                match res {
                                    Ok(()) => wb.show_toast(
                                        FeedbackTone::Success,
                                        if wb.prefs.language.is_english() {
                                            if register {
                                                "Registered .md / .markdown file association"
                                            } else {
                                                "Removed file association"
                                            }
                                        } else if register {
                                            "已注册 .md / .markdown 文件关联"
                                        } else {
                                            "已移除文件关联"
                                        },
                                        cx,
                                    ),
                                    Err(err) => wb.show_toast(FeedbackTone::Error, err, cx),
                                }
                            });
                        }),
                        on_open_dir: Rc::new(move |target, _, cx| {
                            ent9.update(cx, |wb, cx| {
                                let dir = match target {
                                    SettingsDirTarget::AppData => wb.app_data_dir.clone(),
                                    SettingsDirTarget::Themes => {
                                        custom_themes_dir(&wb.app_data_dir)
                                    }
                                    SettingsDirTarget::Templates => {
                                        user_templates_dir(&wb.app_data_dir)
                                    }
                                };
                                if !wb.preview {
                                    let _ = std::fs::create_dir_all(&dir);
                                }
                                cx.reveal_path(&dir);
                            });
                        }),
                        on_close: Rc::new(move |w, cx| {
                            ent6.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                wb.open_font_picker = None;
                                wb.recording_shortcut_id = None;
                                wb.focus_tab(wb.active_tab, w, cx);
                                cx.notify();
                            });
                        }),
                    },
                ))
            }
            OverlayKind::Export => {
                let ent = cx.entity();
                let ent_t = ent.clone();
                let ent_c = ent.clone();
                let ent_toc = ent.clone();
                let ent_td = ent.clone();
                let ent_sh = ent.clone();
                let ent_in = ent.clone();
                let ent_lp = ent.clone();
                let ent_go = ent.clone();
                let ent_open = ent.clone();
                let ent_rev = ent.clone();
                let ent_cl = ent.clone();
                root.child(render_export_dialog(
                    &self.export,
                    lang,
                    pal,
                    &self.exp_title_input,
                    &self.exp_subtitle_input,
                    &self.exp_author_input,
                    &self.exp_date_input,
                    Rc::new(move |fmt, _, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.export.format = fmt;
                            wb.export.error = None;
                            cx.notify();
                        });
                    }),
                    Rc::new(move |tid, _, cx| {
                        ent_t.update(cx, |wb, cx| {
                            wb.export.template_id = tid.clone();
                            if let Some(tpl) = wb.export.templates.iter().find(|t| t.id == tid) {
                                wb.export.metadata.show_cover = tpl.defaults.show_cover;
                                wb.export.metadata.show_toc = tpl.defaults.show_toc;
                                wb.export.metadata.toc_depth = tpl.defaults.toc_depth;
                                wb.export.metadata.shift_headings = tpl.defaults.shift_headings;
                            }
                            cx.notify();
                        });
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_c.update(cx, |wb, cx| {
                            wb.export.metadata.show_cover = v;
                            cx.notify();
                        });
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_toc.update(cx, |wb, cx| {
                            wb.export.metadata.show_toc = v;
                            cx.notify();
                        });
                    }),
                    Rc::new(move |d, _, cx| {
                        ent_td.update(cx, |wb, cx| {
                            wb.export.metadata.toc_depth = (d as u8).clamp(1, 5);
                            cx.notify();
                        });
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_sh.update(cx, |wb, cx| {
                            wb.export.metadata.shift_headings = v;
                            cx.notify();
                        });
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_in.update(cx, |wb, cx| {
                            wb.export.inline_html_images = v;
                            cx.notify();
                        });
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_lp.update(cx, |wb, cx| {
                            wb.export.light_print = v;
                            cx.notify();
                        });
                    }),
                    Rc::new(move |typ_only, w, cx| {
                        ent_go.update(cx, |wb, cx| wb.run_export(typ_only, w, cx));
                    }),
                    Rc::new(move |path, _, cx| {
                        ent_open.update(cx, |_, cx| {
                            let url = encode_file_url(&path);
                            cx.open_url(&url);
                        });
                    }),
                    Rc::new(move |path, _, cx| {
                        ent_rev.update(cx, |_, cx| cx.reveal_path(&path));
                    }),
                    Rc::new(move |w, cx| {
                        ent_cl.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.focus_tab(wb.active_tab, w, cx);
                            cx.notify();
                        });
                    }),
                ))
            }
            OverlayKind::LinkDialog => {
                let ent_d = cx.entity();
                let link_title = if english { "Edit Link" } else { "编辑链接" };
                let cancel_lbl = if english { "Cancel" } else { "取消" };
                let remove_lbl = if english {
                    "Remove Link"
                } else {
                    "移除链接"
                };
                let apply_lbl = if english { "Apply" } else { "应用" };
                root.child(
                    UiDialog::new("link-dialog", link_title, pal)
                        .width(440.0)
                        .on_dismiss(move |w, cx| {
                            ent_d.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                wb.focus_tab(wb.active_tab, w, cx);
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .text_color(Palette::hsla(pal.muted))
                                        .child(if english {
                                            "Enter an HTTPS URL, relative file path, or #heading anchor"
                                        } else {
                                            "输入 HTTPS 网址、相对文件路径或 #标题锚点"
                                        }),
                                )
                                .child(UiTextField::new(&self.link_input)),
                        )
                        .footer_action(
                            UiButton::new("link-cancel", cancel_lbl, pal)
                                .tone(ButtonTone::Ghost)
                                .on_click(cx.listener(|wb, _, w, cx| {
                                    wb.overlay = OverlayKind::None;
                                    wb.focus_tab(wb.active_tab, w, cx);
                                    cx.notify();
                                })),
                        )
                        .footer_action(
                            UiButton::new("link-remove", remove_lbl, pal)
                                .tone(ButtonTone::Secondary)
                                .on_click(cx.listener(|wb, _, w, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer
                                            .update(cx, |v, cx| v.apply_link_href("", w, cx));
                                    }
                                    cx.notify();
                                })),
                        )
                        .footer_action(
                            UiButton::new("link-apply", apply_lbl, pal)
                                .tone(ButtonTone::Primary)
                                .on_click(cx.listener(|wb, _, w, cx| {
                                    let url = wb.link_input.read(cx).value().to_string();
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer
                                            .update(cx, |v, cx| v.apply_link_href(&url, w, cx));
                                    }
                                    cx.notify();
                                })),
                        ),
                )
            }
            OverlayKind::Lightbox(ref content) => {
                let ent_d = cx.entity();
                let close_lbl = if english { "Close" } else { "关闭" };
                let (title, body_el): (&'static str, AnyElement) = match content {
                    LightboxContent::Image { path, caption, url } => {
                        let cap = if caption.is_empty() {
                            url.clone()
                        } else {
                            caption.clone()
                        };
                        let el = div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                gpui_kit::img(path.clone())
                                    .max_w(px(760.0))
                                    .max_h(px(520.0))
                                    .object_fit(gpui_kit::ObjectFit::Contain)
                                    .rounded(px(8.0)),
                            )
                            .when(!cap.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(Palette::hsla(pal.muted))
                                        .child(cap),
                                )
                            })
                            .into_any_element();
                        (
                            if english {
                                "Image Preview"
                            } else {
                                "图片预览"
                            },
                            el,
                        )
                    }
                    LightboxContent::Mermaid { source, .. } => {
                        let rendered = render_mermaid_lightbox(source, 760.0, pal);
                        let el = match rendered {
                            Some(e) => e,
                            None => div()
                                .text_size(px(13.5))
                                .text_color(Palette::hsla(pal.muted))
                                .child(source.clone())
                                .into_any_element(),
                        };
                        (
                            if english {
                                "Mermaid Diagram"
                            } else {
                                "Mermaid 图表预览"
                            },
                            el,
                        )
                    }
                    LightboxContent::Math { source, .. } => {
                        let el = render_math_lightbox_body(source, pal, 28.0, cx);
                        (
                            if english {
                                "Math Formula"
                            } else {
                                "数学公式预览"
                            },
                            el,
                        )
                    }
                };
                let copy_val = match content {
                    LightboxContent::Image { url, .. } => url.clone(),
                    LightboxContent::Mermaid { source, .. }
                    | LightboxContent::Math { source, .. } => source.clone(),
                };
                let copy_png_src = match content {
                    LightboxContent::Mermaid { source, .. } => Some((true, source.clone())),
                    LightboxContent::Math { source, .. } => Some((false, source.clone())),
                    LightboxContent::Image { .. } => None,
                };
                let mut dlg = UiDialog::new("lightbox-dialog", title, pal)
                    .width(820.0)
                    .on_dismiss(move |w, cx| {
                        ent_d.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.focus_tab(wb.active_tab, w, cx);
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .w_full()
                            .max_h(px(580.0))
                            .overflow_y_scrollbar()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(body_el),
                    )
                    .footer_action(
                        UiButton::new(
                            "lightbox-copy",
                            if english {
                                "Copy Source"
                            } else {
                                "复制源码"
                            },
                            pal,
                        )
                        .tone(ButtonTone::Secondary)
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                            wb.show_toast(
                                FeedbackTone::Success,
                                if english { "Copied" } else { "已复制" },
                                cx,
                            );
                        })),
                    );
                if let Some((is_mermaid, src_str)) = copy_png_src {
                    dlg = dlg.footer_action(
                        UiButton::new(
                            "lightbox-copy-img",
                            if english {
                                "Copy Image"
                            } else {
                                "复制图片"
                            },
                            pal,
                        )
                        .tone(ButtonTone::Secondary)
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            let png_opt = if is_mermaid {
                                rasterize_mermaid_png(&src_str, pal)
                            } else {
                                rasterize_math_png(&src_str, pal)
                            };
                            if let Some(png_bytes) = png_opt {
                                let img = Image::from_bytes(ImageFormat::Png, png_bytes);
                                cx.write_to_clipboard(ClipboardItem::new_image(&img));
                                wb.show_toast(
                                    FeedbackTone::Success,
                                    if english {
                                        "Copied PNG to clipboard"
                                    } else {
                                        "已复制图片到剪贴板"
                                    },
                                    cx,
                                );
                            }
                        })),
                    );
                }
                dlg = dlg.footer_action(
                    UiButton::new("lightbox-close", close_lbl, pal)
                        .tone(ButtonTone::Primary)
                        .on_click(cx.listener(|wb, _, w, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.focus_tab(wb.active_tab, w, cx);
                            cx.notify();
                        })),
                );
                root.child(dlg)
            }
            OverlayKind::CloseConfirm { tab_idx } => {
                let name = self
                    .tabs
                    .get(tab_idx)
                    .map_or_else(|| "Document".into(), |t| t.title.clone());
                let ent_d = cx.entity();
                root.child(
                    UiDialog::new("close-confirm", tr(lang, "dialogs.close_title"), pal)
                        .width(420.0)
                        .on_dismiss(move |_, cx| {
                            ent_d.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(Palette::hsla(pal.muted))
                                .child(tr_name(lang, "dialogs.close_message", &name)),
                        )
                        .footer_action(
                            UiButton::new("cc-cancel", tr(lang, "dialogs.cancel"), pal)
                                .tone(ButtonTone::Ghost)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.overlay = OverlayKind::None;
                                    cx.notify();
                                })),
                        )
                        .footer_action(
                            UiButton::new("cc-discard", tr(lang, "dialogs.discard"), pal)
                                .tone(ButtonTone::Danger)
                                .on_click(cx.listener(move |wb, _, window, cx| {
                                    wb.force_close_tab(tab_idx, window, cx);
                                })),
                        )
                        .footer_action(
                            UiButton::new("cc-save", tr(lang, "dialogs.save"), pal)
                                .tone(ButtonTone::Primary)
                                .on_click(cx.listener(move |wb, _, window, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(tab) = wb.tabs.get(tab_idx) {
                                        let tab_id = tab.id;
                                        if tab.path.is_none() {
                                            wb.close_after_save = Some(PendingClose::Tab(tab_id));
                                        }
                                        wb.save_tab_at(tab_idx, false, window, cx);
                                        if wb
                                            .tabs
                                            .get(tab_idx)
                                            .is_some_and(|t| t.id == tab_id && !t.is_dirty(cx))
                                        {
                                            wb.force_close_tab(tab_idx, window, cx);
                                        }
                                    }
                                })),
                        ),
                )
            }
            OverlayKind::ExitConfirm => {
                let count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
                let ent_d = cx.entity();
                root.child(
                    UiDialog::new("exit-confirm", tr(lang, "dialogs.exit_title"), pal)
                        .width(460.0)
                        .on_dismiss(move |_, cx| {
                            ent_d.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .text_size(px(13.5))
                                .text_color(Palette::hsla(pal.muted))
                                .child(tr_count(lang, "dialogs.exit_message", count)),
                        )
                        .footer_action(
                            UiButton::new("ex-cancel", tr(lang, "dialogs.cancel"), pal)
                                .tone(ButtonTone::Ghost)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.overlay = OverlayKind::None;
                                    cx.notify();
                                })),
                        )
                        .footer_action(
                            UiButton::new("ex-discard", tr(lang, "dialogs.discard"), pal)
                                .tone(ButtonTone::Danger)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.force_quit_confirmed = true;
                                    wb.recovery.clear_sync();
                                    cx.quit();
                                })),
                        )
                        .footer_action(
                            UiButton::new("ex-keep", tr(lang, "dialogs.keep_drafts"), pal)
                                .tone(ButtonTone::Secondary)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.force_quit_confirmed = true;
                                    wb.recovery.flush_sync(wb.build_recovery_journal(cx));
                                    cx.quit();
                                })),
                        )
                        .footer_action(
                            UiButton::new("ex-save-all", tr(lang, "dialogs.save_all_exit"), pal)
                                .tone(ButtonTone::Primary)
                                .on_click(cx.listener(|wb, _, window, cx| {
                                    for i in 0..wb.tabs.len() {
                                        if wb.tabs[i].path.is_some() && wb.tabs[i].is_dirty(cx) {
                                            wb.save_tab_at(i, false, window, cx);
                                        }
                                    }
                                    if wb.tabs.iter().any(|t| t.is_dirty(cx)) {
                                        if !matches!(wb.overlay, OverlayKind::ConflictDialog { .. }) {
                                            wb.overlay = OverlayKind::None;
                                        }
                                        wb.show_toast(
                                            FeedbackTone::Warning,
                                            if wb.prefs.language.is_english() {
                                                "Untitled or conflicted documents must be saved manually"
                                            } else {
                                                "部分未命名或冲突文档需先手动保存"
                                            },
                                            cx,
                                        );
                                    } else {
                                        wb.force_quit_confirmed = true;
                                        wb.recovery.flush_sync(wb.build_recovery_journal(cx));
                                        cx.quit();
                                    }
                                })),
                        ),
                )
            }
            OverlayKind::ConflictDialog { tab_idx } => {
                let ent_d = cx.entity();
                root.child(
                    UiDialog::new("conflict-dlg", tr(lang, "dialogs.conflict_title"), pal)
                        .width(440.0)
                        .on_dismiss(move |_, cx| {
                            ent_d.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                cx.notify();
                            });
                        })
                        .child(UiInlineNotice::new(
                            FeedbackTone::Warning,
                            tr(lang, "dialogs.conflict_message"),
                            pal,
                        ))
                        .footer_action(
                            UiButton::new("cf-cancel", tr(lang, "dialogs.cancel"), pal)
                                .tone(ButtonTone::Ghost)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.overlay = OverlayKind::None;
                                    cx.notify();
                                })),
                        )
                        .footer_action(
                            UiButton::new("cf-reload", tr(lang, "dialogs.reload_disk"), pal)
                                .tone(ButtonTone::Secondary)
                                .on_click(cx.listener(move |wb, _, _, cx| {
                                    wb.reload_tab_from_disk(tab_idx, cx);
                                })),
                        )
                        .footer_action(
                            UiButton::new("cf-save-copy", tr(lang, "menu.save_as"), pal)
                                .tone(ButtonTone::Primary)
                                .on_click(cx.listener(move |wb, _, window, cx| {
                                    wb.overlay = OverlayKind::None;
                                    wb.save_tab_at(tab_idx, true, window, cx);
                                })),
                        ),
                )
            }
        };

        if let Some((tone, msg, _)) = &self.toast {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(36.0))
                    .right(px(18.0))
                    .child(UiToast::new(*tone, msg.clone(), pal)),
            );
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OverlayKind, SettingsTab, WELCOME_SAMPLE, compute_tab_display_labels,
        resolve_active_toc_heading, step_escape_overlay,
    };
    use crate::prose_engine::ProseEngine;
    use std::path::Path;

    #[test]
    fn step_escape_overlay_dismisses_nested_settings_and_modals() {
        let mut overlay = OverlayKind::Settings(SettingsTab::Shortcuts);
        let mut rec = Some("save_doc".to_owned());
        let mut fp = Some(0usize);

        // First Esc cancels shortcut recording while keeping Settings open.
        assert!(step_escape_overlay(&mut overlay, &mut rec, &mut fp));
        assert!(matches!(
            overlay,
            OverlayKind::Settings(SettingsTab::Shortcuts)
        ));
        assert_eq!(rec, None);

        // Next Esc closes the open font picker popover while keeping Settings open.
        assert!(step_escape_overlay(&mut overlay, &mut rec, &mut fp));
        assert!(matches!(
            overlay,
            OverlayKind::Settings(SettingsTab::Shortcuts)
        ));
        assert_eq!(fp, None);

        // Final Esc closes Settings itself.
        assert!(step_escape_overlay(&mut overlay, &mut rec, &mut fp));
        assert!(matches!(overlay, OverlayKind::None));
        assert!(!step_escape_overlay(&mut overlay, &mut rec, &mut fp));

        // Direct Esc dismissal works across Export, CommandPalette, and FileMenu.
        for kind in [
            OverlayKind::Export,
            OverlayKind::CommandPalette,
            OverlayKind::FileMenu,
        ] {
            let mut ov = kind;
            let mut r = None;
            let mut p = None;
            assert!(step_escape_overlay(&mut ov, &mut r, &mut p));
            assert!(matches!(ov, OverlayKind::None));
        }
    }

    #[test]
    fn resolve_active_toc_heading_tracks_nested_positions() {
        let headings = vec![
            (10usize, 1u8, "Intro".to_owned()),
            (45usize, 2u8, "Setup".to_owned()),
            (110usize, 3u8, "Details".to_owned()),
            (200usize, 2u8, "Next".to_owned()),
        ];
        assert_eq!(resolve_active_toc_heading(&[], 50), None);
        assert_eq!(resolve_active_toc_heading(&headings, 0), None);
        assert_eq!(resolve_active_toc_heading(&headings, 9), None);
        assert_eq!(resolve_active_toc_heading(&headings, 10), Some(0));
        assert_eq!(resolve_active_toc_heading(&headings, 44), Some(0));
        assert_eq!(resolve_active_toc_heading(&headings, 45), Some(1));
        assert_eq!(resolve_active_toc_heading(&headings, 150), Some(2));
        assert_eq!(resolve_active_toc_heading(&headings, 999), Some(3));
    }

    #[test]
    fn compute_tab_display_labels_disambiguates_duplicate_names() {
        let p1 = Path::new(r"D:\notes\work\readme.md");
        let p2 = Path::new(r"D:\notes\personal\readme.md");
        let p3 = Path::new(r"D:\notes\todo.md");
        let items = vec![
            ("readme.md".to_owned(), Some(p1)),
            ("readme.md".to_owned(), Some(p2)),
            ("todo.md".to_owned(), Some(p3)),
            ("未命名文档".to_owned(), None),
        ];
        let labels = compute_tab_display_labels(&items);
        assert_eq!(labels[0], "readme.md — work");
        assert_eq!(labels[1], "readme.md — personal");
        assert_eq!(labels[2], "todo.md");
        assert_eq!(labels[3], "未命名文档");
    }

    #[test]
    fn welcome_sample_round_trips_cleanly_in_prose_engine() {
        let mut engine = ProseEngine::from_markdown(WELCOME_SAMPLE);
        assert!(
            engine.load_error().is_none(),
            "WELCOME_SAMPLE failed to load into ProseEngine: {:?}",
            engine.load_error()
        );
        let headings = engine.headings();
        assert!(
            headings.len() >= 4,
            "expected welcome headings, got {}",
            headings.len()
        );
        let md = engine.to_markdown();
        assert_eq!(md, WELCOME_SAMPLE);
    }
}
