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
    UiTextField, UiToast, ui_icon,
};
use crate::desktop::updater::{
    DownloadProgress, UpdateError, UpdateState, check_latest_release, cleanup_old_updates,
    default_updates_dir, download_and_stage_update, format_bytes, launch_staged_update,
};
use crate::desktop::writer::{Changed, LightboxContent, Writer};
use crate::export::html::{HtmlExportOptions, export_to_html_with_report};
use crate::export::typst::{
    TypstExportRequest, default_metadata_for_doc,
    frontmatter::parse_frontmatter,
    run_typst_export,
    templates::{list_templates, user_templates_dir},
};
use crate::i18n::{tr, tr_count, tr_name};
use crate::mv_core::document::DocumentStats;
use crate::preferences::{
    AppearanceMode, CUSTOMIZABLE_SHORTCUTS, DEFAULT_SIDEBAR_WIDTH, DEFAULT_TOC_WIDTH,
    LineEndingPref, MAX_SIDEBAR_WIDTH, MAX_TOC_WIDTH, MIN_SIDEBAR_WIDTH, MIN_TOC_WIDTH,
    Preferences, TocPosition, WorkspaceSession, format_shortcut_display, load_preferences,
    match_workspace_query, normalize_workspace_path, same_workspace_path, save_preferences,
};
use crate::projection::ViewMode;
use crate::search::{compile_pattern, find_matches};
use crate::session::{RecoveryDoc, RecoveryJournal, default_app_data_dir};
use crate::storage::{
    FileSnapshot, FolderEntry, StorageError, display_path, read_markdown_file,
    save_image_with_extension, save_markdown_guarded, scan_workspace_folder,
    unsaved_assets_base_dir, write_atomic_file,
};
use crate::updater::{
    CURRENT_VERSION, GITHUB_REPO, InstallKind, RELEASES_PAGE_URL, ReleaseInfo, should_auto_check,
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
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, PathPromptOptions, Pixels, Point,
    Render, ScrollEvent, ScrollHandle, StatefulInteractiveElement, Styled, StyledImage,
    Subscription, Window, div, point, px, rgb, transparent_black,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub(crate) const WELCOME_SAMPLE: &str = r#"---
title: "MarkType — 落笔如诗，排版成章"
subtitle: "原生 Rust · GPUI 即时渲染 · Typst 出版级导出"
author: "MarkType"
---

# 欢迎使用 MarkType

**MarkType** 是一款面向长文写作与技术出版的本地优先原生 Markdown 编辑器。默认采用 **Live Preview（即时渲染）**：光标离开时呈现精致排版，光标所在行自动展开源码标记，按 `Ctrl+Shift+M` 可随时切换纯源码视图。

> [!TIP]
> 在空行输入 `/` 可唤起双栏斜杠菜单。选中文字后可使用浮动格式条。按 `Ctrl+Shift+P` 或点击左上角主菜单中的“导出 Typst PDF”即可生成 PDF。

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

fn menu_origin(anchor: f32, viewport: f32, size: f32) -> f32 {
    let limit = (viewport - size - 8.0).max(8.0);
    let position = if anchor > limit {
        anchor - size
    } else {
        anchor
    };
    position.clamp(8.0, limit)
}

fn local_link_target(link: &str) -> (PathBuf, Option<&str>) {
    // Split first so a literal %23 in a filename remains part of its name.
    let (path, fragment) = link
        .split_once('#')
        .map_or((link, None), |(path, frag)| (path, Some(frag)));
    let path = path.split('?').next().unwrap_or(path);
    (
        crate::export::percent_decode_path(path).into(),
        fragment.filter(|s| !s.is_empty()),
    )
}

fn draft_title<'a>(prefix: &str, titles: impl IntoIterator<Item = &'a str>) -> String {
    let used: std::collections::HashSet<_> = titles.into_iter().collect();
    let mut n = 1;
    while used.contains(format!("{prefix} {n}").as_str()) {
        n += 1;
    }
    format!("{prefix} {n}")
}

/// Compute disambiguated display labels for open tabs: unique filenames stay
/// concise, while duplicate filenames append ` — <parent_dir>`.
pub(crate) fn compute_tab_display_labels(items: &[(String, Option<&Path>)]) -> Vec<String> {
    use std::collections::HashMap;
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (title, _) in items {
        *counts.entry(title.to_ascii_lowercase()).or_insert(0) += 1;
    }
    let mut labels: Vec<_> = items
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
        .collect();
    // Two files can share both their filename and their immediate parent name.
    counts.clear();
    for label in &labels {
        *counts.entry(label.to_ascii_lowercase()).or_default() += 1;
    }
    for (label, (title, path)) in labels.iter_mut().zip(items) {
        if counts[&label.to_ascii_lowercase()] > 1
            && let Some(parent) = path.and_then(Path::parent)
        {
            *label = format!("{title} — {}", parent.display());
        }
    }
    labels
}

/// Clamp docked outline width against fixed bounds and available canvas space
/// so the editor always retains at least 480px.
pub(crate) fn clamp_toc_width(raw_width: f32, canvas_w: f32) -> f32 {
    let max_for_canvas = (canvas_w - 480.0).clamp(MIN_TOC_WIDTH, MAX_TOC_WIDTH);
    if raw_width.is_finite() {
        raw_width.clamp(MIN_TOC_WIDTH, max_for_canvas)
    } else {
        DEFAULT_TOC_WIDTH.min(max_for_canvas)
    }
}

/// Clamp left workspace sidebar width against fixed bounds and viewport width
/// so the main workspace keeps at least 520px.
pub(crate) fn clamp_sidebar_width(raw_width: f32, vp_w: f32) -> f32 {
    let max_for_vp = (vp_w - 520.0).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
    if raw_width.is_finite() {
        raw_width.clamp(MIN_SIDEBAR_WIDTH, max_for_vp)
    } else {
        DEFAULT_SIDEBAR_WIDTH.min(max_for_vp)
    }
}

/// Compute the active heading index in `headings` for byte/UTF-16 position `pos`.
pub(crate) fn resolve_active_toc_heading(
    headings: &[(usize, u8, String)],
    pos: usize,
) -> Option<usize> {
    headings
        .partition_point(|(h_pos, _, _)| *h_pos <= pos)
        .checked_sub(1)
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

mod save;
use save::{AfterSave, SaveQueue};

/// A save or reload can change the baseline without changing the editor
/// revision. Keep the comparison cache tied to the baseline it describes.
struct SavedText {
    text: String,
    comparison: Cell<Option<(u64, bool)>>,
}

impl SavedText {
    fn new(text: String) -> Self {
        Self {
            text,
            comparison: Cell::new(None),
        }
    }

    fn differs_from(&self, doc: &crate::mv_core::document::Document) -> bool {
        let revision = doc.revision();
        if let Some((cached, dirty)) = self.comparison.get()
            && cached == revision
        {
            return dirty;
        }
        let dirty = self.text != doc.source();
        self.comparison.set(Some((revision, dirty)));
        dirty
    }
}

pub(crate) struct TabState {
    pub id: usize,
    pub title: String,
    pub path: Option<PathBuf>,
    pub file: Option<FileSnapshot>,
    saved: SavedText,
    pub conflict: bool,
    pub recovered: bool,
    pub is_initial_welcome: bool,
    draft_assets: Vec<String>,
    pub writer: Entity<Writer>,
    _sub: Subscription,
}

fn selected_or_next_match(
    matches: &[std::ops::Range<usize>],
    selected: std::ops::Range<usize>,
    head: usize,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    // Results are ordered and disjoint. A forward selection ends immediately
    // after the selected match; a reverse selection starts at the match.
    let next = matches.partition_point(|r| r.start < head);
    if next > 0 && matches[next - 1] == selected {
        return Some(next - 1);
    }
    Some(if next == matches.len() { 0 } else { next })
}

impl TabState {
    fn document_identity(&self, cx: &App) -> String {
        if let Some(path) = self.path.as_deref() {
            return display_path(path);
        }
        if self.is_initial_welcome && !self.is_dirty(cx) {
            return self.title.clone();
        }
        let source = self.writer.read(cx).markdown_source();
        let head = &source[..source.floor_char_boundary(256)];
        match head.lines().map(str::trim).find(|line| !line.is_empty()) {
            Some(line) => format!(
                "{} — {}",
                self.title,
                line.chars().take(42).collect::<String>()
            ),
            None => self.title.clone(),
        }
    }

    fn search_extent(&self, cx: &App) -> usize {
        let writer = self.writer.read(cx);
        if writer.uses_prose_canvas() {
            writer.prose.doc().content().size()
        } else {
            writer.markdown_source().len()
        }
    }

    fn search_version(&self, cx: &App) -> (usize, bool, u64) {
        let v = self.writer.read(cx);
        let prose = v.uses_prose_canvas();
        let revision = if prose {
            v.prose.revision()
        } else {
            v.editor.document.revision()
        };
        (self.id, prose, revision)
    }

    fn mark_saved(&mut self, snap: FileSnapshot, content: String, cx: &mut App) {
        self.writer.update(cx, |v, cx| {
            if v.accept_saved_markdown(&content) {
                cx.emit(Changed::Text);
                cx.notify();
            }
        });
        self.file = Some(snap);
        self.saved = SavedText::new(content);
        self.conflict = false;
        self.recovered = false;
        self.is_initial_welcome = false;
        self.draft_assets.clear();
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.recovered
            || self
                .saved
                .differs_from(&self.writer.read(cx).editor.document)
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
    WorkspaceSwitcher,
    ShortcutsHelp,
    Settings(SettingsTab),
    Export,
    LinkDialog,
    Lightbox(LightboxContent),
    CloseConfirm {
        tab_id: usize,
    },
    ExitConfirm,
    ConflictDialog {
        tab_id: usize,
        pending: SaveQueue,
    },
    UpdateDialog,
}

#[derive(Clone, Copy, Debug)]
struct TocResizeDrag {
    start_x: f32,
    start_width: f32,
    on_right: bool,
}

#[derive(Clone, Copy, Debug)]
struct SidebarResizeDrag {
    start_x: f32,
    start_width: f32,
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
    sidebar_resizing: Option<SidebarResizeDrag>,
    sidebar_resize_hover: bool,
    toc_pinned: bool,
    toc_narrow_open: bool,
    toc_hover: bool,
    toc_resizing: Option<TocResizeDrag>,
    toc_resize_hover: bool,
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
    save_prompt_open: bool,
    export_inputs_dirty: bool,
    last_theme: Option<(String, bool, u8, String, String)>,
    cmd_palette_selected: usize,
    cmd_palette_scroll: ScrollHandle,
    ws_switcher_selected: usize,
    ws_switcher_scroll: ScrollHandle,
    toast: Option<(FeedbackTone, String, u64)>,
    toast_seq: u64,
    find: FindState,
    export: ExportDialogState,
    recording_shortcut_id: Option<String>,
    shortcut_notice: Option<(FeedbackTone, String)>,
    open_font_picker: Option<usize>,
    dirty_since: Option<Instant>,
    last_checkpoint_at: Instant,
    recovery: Option<RecoveryCoordinator>,
    image_cache: RemoteImageCache,
    install_kind: InstallKind,
    update_state: UpdateState,
    update_scroll: ScrollHandle,
    // Inputs & scroll handles
    sidebar_filter_input: Entity<InputState>,
    find_query_input: Entity<InputState>,
    find_replace_input: Entity<InputState>,
    cmd_palette_input: Entity<InputState>,
    ws_switcher_input: Entity<InputState>,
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
    tab_menu_scroll: ScrollHandle,
    last_tab_bar_width: f32,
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
        let mut prefs = if preview {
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
        prefs.shortcuts.retain(|_, key| {
            super::valid_gpui_shortcut(key) && super::reserved_shortcut(key).is_none()
        });
        super::apply_custom_shortcuts(&prefs.shortcuts, cx);

        let mut recovery_warnings = Vec::new();
        let (recovery, previous_session) = if preview {
            (None, None)
        } else {
            match RecoveryCoordinator::start(app_data_dir.clone(), &mut recovery_warnings) {
                Ok((coordinator, journal)) => (Some(coordinator), journal),
                Err(err) => {
                    recovery_warnings.push(err);
                    (None, None)
                }
            }
        };
        let image_cache = RemoteImageCache::new(preview);
        let install_kind = std::env::current_exe()
            .ok()
            .map(|p| InstallKind::detect_install_kind(&p))
            .unwrap_or(InstallKind::Portable);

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
        let ws_switcher_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(prefs.language, "workspace.search_placeholder"))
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
            sidebar_resizing: None,
            sidebar_resize_hover: false,
            toc_pinned: toc_auto_open,
            toc_narrow_open: false,
            toc_hover: false,
            toc_resizing: None,
            toc_resize_hover: false,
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
            save_prompt_open: false,
            export_inputs_dirty: false,
            last_theme: Some(initial_theme_key),
            cmd_palette_selected: 0,
            cmd_palette_scroll: ScrollHandle::new(),
            ws_switcher_selected: 0,
            ws_switcher_scroll: ScrollHandle::new(),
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
            install_kind,
            update_state: UpdateState::Idle,
            update_scroll: ScrollHandle::new(),
            sidebar_filter_input,
            find_query_input,
            find_replace_input,
            cmd_palette_input,
            ws_switcher_input,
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
            tab_menu_scroll: ScrollHandle::new(),
            last_tab_bar_width: 0.0,
            settings_scroll: ScrollHandle::new(),
            font_picker_scroll: ScrollHandle::new(),
            localized_subs: Vec::new(),
            _subs: subs,
        };
        wb.localized_subs = wb.subscribe_localized_inputs(cx);

        // Restore recovery journal if not in preview mode
        let mut restored_dirty = false;
        let mut missing_clean_files = 0usize;
        if let Some(journal) = previous_session {
            wb.recent_paths = journal.recent_paths;
            if let Some(folder) = journal.folder_root
                && folder.is_dir()
            {
                let normalized = normalize_workspace_path(&folder);
                wb.folder_entries = scan_workspace_folder(&normalized);
                wb.folder_root = Some(normalized.clone());
                if wb.prefs.record_workspace(&normalized) && !preview {
                    wb.persist_prefs();
                }
            }
            let mut active = 0;
            for (index, rdoc) in journal.docs.into_iter().enumerate() {
                // Restore the actual saved view before interpreting its cursor position.
                let mode = match rdoc.view_mode.as_str() {
                    "source" => ViewMode::Source,
                    "reading" => ViewMode::Reading,
                    _ => ViewMode::LivePreview,
                };
                let mut args = NewTabArgs {
                    title: rdoc.title,
                    path: rdoc.path,
                    file: None,
                    saved_sha256: rdoc.saved_sha256,
                    force_crlf: rdoc.line_ending_crlf,
                    content: rdoc.content,
                    mode,
                    recovered: rdoc.dirty,
                };
                if let Some(path) = args.path.as_deref()
                    && !args.recovered
                {
                    let Ok(loaded) = read_markdown_file(path) else {
                        missing_clean_files += 1;
                        continue;
                    };
                    args.file = Some(loaded.snapshot);
                    args.content = loaded.text;
                    args.force_crlf = false;
                }
                if index <= journal.active_tab {
                    active = wb.tabs.len();
                }
                wb.push_tab_with_content(args, window, cx);
                if let Some(tab) = wb.tabs.last_mut() {
                    if tab.recovered
                        && let Some(recovery) = &mut wb.recovery
                    {
                        recovery
                            .note_restored(tab.id, tab.writer.read(cx).editor.document.revision());
                    }
                    tab.draft_assets = rdoc.draft_assets;
                    tab.writer.update(cx, |v, cx| {
                        let cursor = if v.uses_prose_canvas() {
                            rdoc.cursor_prose.unwrap_or(rdoc.cursor_byte)
                        } else {
                            rdoc.cursor_byte
                        };
                        v.restore_viewport_cx(cursor, rdoc.scroll_y_bits, cx);
                    });
                }
                restored_dirty |= rdoc.dirty;
            }
            wb.active_tab = active;
            wb.tab_scroll.scroll_to_item(active);
        }

        if !initial_paths.is_empty() {
            wb.open_external_paths(initial_paths, window, cx);
        }
        if wb.tabs.is_empty() {
            wb.push_tab_with_content(
                NewTabArgs {
                    title: tr(wb.prefs.language, "app.welcome"),
                    path: None,
                    file: None,
                    saved_sha256: None,
                    force_crlf: false,
                    content: wb.welcome_content(),
                    mode: ViewMode::LivePreview,
                    recovered: false,
                },
                window,
                cx,
            );
            if let Some(tab) = wb.tabs.first_mut() {
                tab.is_initial_welcome = true;
            }
        }
        if !recovery_warnings.is_empty() {
            let msg = tr_name(
                wb.prefs.language,
                "dialogs.recovery_warning",
                &recovery_warnings.join("\n"),
            );
            wb.show_toast(FeedbackTone::Warning, msg, cx);
        } else if restored_dirty {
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

        if !preview {
            let auto_check = wb.prefs.auto_check_updates;
            let last_check = wb.prefs.last_update_check_epoch;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .spawn(async move {
                        cleanup_old_updates(&default_updates_dir());
                    })
                    .await;
                if !should_auto_check(auto_check, last_check, now_epoch_secs()) {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(4)).await;
                cx.update(|cx| {
                    if let Some(entity) = this.upgrade() {
                        entity.update(cx, |wb, cx| {
                            wb.start_update_check(false, false, cx);
                        });
                    }
                });
            })
            .detach();
        }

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
                    this.reveal_find_match(cx);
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
            cx.subscribe(&self.ws_switcher_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let empty = this.ws_switcher_input.read(cx).value().trim().is_empty();
                    this.ws_switcher_selected = if empty {
                        this.default_workspace_switcher_selection()
                    } else {
                        0
                    };
                    this.ws_switcher_scroll
                        .scroll_to_item(this.ws_switcher_selected);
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
        let ws_val = self.ws_switcher_input.read(cx).value().to_string();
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
        self.ws_switcher_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(ws_val)
                .placeholder(tr(lang, "workspace.search_placeholder"))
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

    fn welcome_content(&self) -> String {
        let mut out = String::with_capacity(WELCOME_SAMPLE.len());
        for (i, part) in WELCOME_SAMPLE.split('`').enumerate() {
            if i > 0 {
                out.push('`');
            }
            let id = match part {
                "Ctrl+Shift+P" => "export_typst",
                "Ctrl+Shift+M" => "toggle_source",
                "Ctrl+P" => "command_palette",
                "Ctrl+\\" => "toggle_sidebar",
                "Ctrl+F" => "find_replace",
                "Ctrl+H" => "open_replace",
                "F8" => "paragraph_focus",
                "F9" => "typewriter",
                _ => {
                    out.push_str(part);
                    continue;
                }
            };
            out.push_str(&self.format_shortcut_hint(id));
        }
        out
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
        if self.find.scope.take().is_some() {
            self.find.open = false;
        }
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
        if self.active_tab != idx {
            self.active_tab = idx;
            self.on_active_tab_changed(cx);
        }
        self.tab_scroll.scroll_to_item(idx);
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
            .zip(labels)
            .enumerate()
            .map(|(idx, (tab, label))| {
                let tooltip = tab.document_identity(cx);
                OpenTabSummary {
                    id: tab.id,
                    label,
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
        if let Some(template) = crate::export::typst::find_template(
            &self.export.templates,
            &self.prefs.default_typst_template,
        ) {
            self.export.template_id.clone_from(&template.id);
        }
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
        let title = if path.is_none()
            && (title == tr(self.prefs.language, "app.untitled")
                || self.tabs.iter().any(|tab| tab.title == title))
        {
            draft_title(
                &tr(self.prefs.language, "app.untitled"),
                self.tabs.iter().map(|tab| tab.title.as_str()),
            )
        } else {
            title
        };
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
        let saved = SavedText::new(if recovered {
            String::new()
        } else {
            initial_content.clone()
        });
        let input_blocked = Self::is_blocking_overlay(&self.overlay);
        let prose_font = resolve_prose_font(&self.prefs.prose_font, cx);
        let code_font = resolve_code_font(&self.prefs.code_font, cx);
        let prose_preset = ProseFontPreset::from_pref(&self.prefs.prose_font);
        let english = self.prefs.language.is_english();
        let allow_remote = self.prefs.allow_remote_images;
        let base_dir = path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .or_else(|| Some(unsaved_assets_base_dir()));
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
                    // Navigation also emits Text. Reuse the existing search
                    // results unless the document, tab or canvas changed.
                    if this.find.open && this.matches_are_current(cx) {
                        this.refresh_find_selection(false, cx);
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
            draft_assets: Vec::new(),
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
        let (_, rel) =
            save_image_with_extension(doc_path, &self.prefs.assets_subdir, bytes, format.ext())?;
        Ok(rel)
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
                if doc_path.is_none() {
                    self.tabs[pos].draft_assets.push(rel.clone());
                }
                let url = rel.replace(' ', "%20");
                let alt = if payload.alt.is_empty() {
                    "image"
                } else {
                    payload.alt.as_str()
                };
                self.tabs[pos]
                    .writer
                    .update(cx, |v, cx| v.insert_image_markdown(alt, &url, window, cx));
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
                    if doc_path.is_none() {
                        self.tabs[pos].draft_assets.push(rel.clone());
                    }
                    let url = rel.replace(' ', "%20");
                    let alt = path.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
                    self.tabs[pos]
                        .writer
                        .update(cx, |v, cx| v.insert_image_markdown(alt, &url, window, cx));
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
        let compact_lower: String = trimmed
            .chars()
            .filter(|c| !c.is_control() && !c.is_ascii_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        if compact_lower.starts_with("javascript:")
            || compact_lower.starts_with("vbscript:")
            || compact_lower.starts_with("data:")
        {
            return;
        }
        if let Some(frag) = trimmed.strip_prefix('#') {
            if let Some(tab) = self.tabs.iter().find(|t| t.writer.entity_id() == writer_id) {
                let headings = tab.writer.read(cx).cached_headings();
                if let Some(pos) = crate::mv_core::markdown::resolve_heading_anchor(&headings, frag)
                {
                    tab.writer
                        .update(cx, |v, cx| v.jump_to_outline_pos(pos, window, cx));
                }
            }
            return;
        }
        if let Some(fn_id) = trimmed.strip_prefix('^') {
            if let Some(tab) = self.tabs.iter().find(|t| t.writer.entity_id() == writer_id)
                && let Some(pos) = tab.writer.read(cx).prose.find_footnote_definition(fn_id)
            {
                tab.writer
                    .update(cx, |v, cx| v.jump_to_outline_pos(pos, window, cx));
            }
            return;
        }
        if compact_lower.starts_with("https://")
            || compact_lower.starts_with("http://")
            || compact_lower.starts_with("mailto:")
        {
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
        let (rel_path, fragment) = local_link_target(trimmed);
        let candidate = base_dir.unwrap_or_default().join(rel_path);
        let resolved = if candidate.is_file() {
            Some(candidate)
        } else if candidate.extension().is_none() && candidate.with_extension("md").is_file() {
            Some(candidate.with_extension("md"))
        } else {
            None
        };
        if let Some(file_path) = resolved {
            let ext = file_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "md" | "markdown" | "txt") {
                if let Err(err) = self.open_file_sync(&file_path, false, window, cx) {
                    self.show_toast(FeedbackTone::Error, err, cx);
                } else if let Some(frag) = fragment {
                    let writer = &self.tabs[self.active_tab].writer;
                    let headings = writer.read(cx).cached_headings();
                    if let Some(pos) =
                        crate::mv_core::markdown::resolve_heading_anchor(&headings, frag)
                    {
                        writer.update(cx, |v, cx| v.jump_to_outline_pos(pos, window, cx));
                    } else {
                        let msg = if self.prefs.language.is_english() {
                            format!("Heading not found: {frag}")
                        } else {
                            format!("未找到标题“{frag}”")
                        };
                        self.show_toast(FeedbackTone::Warning, msg, cx);
                    }
                }
            } else {
                cx.open_with_system(&system_open_path(&file_path));
            }
        } else {
            let msg = if self.prefs.language.is_english() {
                format!("Link target not found: {trimmed}")
            } else {
                format!("未找到链接目标：{trimmed}")
            };
            self.show_toast(FeedbackTone::Warning, msg, cx);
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
        let dir = normalize_workspace_path(&dir);
        self.folder_entries = scan_workspace_folder(&dir);
        self.folder_root = Some(dir.clone());
        self.sidebar_open = true;
        self.sidebar_folder_expanded = true;
        if self.prefs.record_workspace(&dir) && !self.preview {
            self.persist_prefs();
        }
        self.dirty_since = Some(Instant::now());
    }

    fn snapshot_current_workspace_tabs(&mut self) -> bool {
        let Some(root) = self.folder_root.clone() else {
            return false;
        };
        let open_tabs: Vec<PathBuf> = self.tabs.iter().filter_map(|t| t.path.clone()).collect();
        let active_file = self.tabs.get(self.active_tab).and_then(|t| t.path.clone());
        self.prefs
            .save_workspace_tabs(&root, open_tabs, active_file)
    }

    fn workspace_display_name(path: &Path) -> String {
        path.file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| display_path(path))
    }

    fn default_workspace_switcher_selection(&self) -> usize {
        if self.prefs.recent_workspaces.len() >= 2
            && self
                .folder_root
                .as_deref()
                .is_some_and(|cur| same_workspace_path(cur, &self.prefs.recent_workspaces[0].path))
        {
            1
        } else {
            0
        }
    }

    fn open_workspace_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot_current_workspace_tabs() && !self.preview {
            self.persist_prefs();
        }
        self.overlay = OverlayKind::WorkspaceSwitcher;
        self.ws_switcher_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.ws_switcher_selected = self.default_workspace_switcher_selection();
        self.ws_switcher_scroll
            .scroll_to_item(self.ws_switcher_selected);
        Self::focus_input(&self.ws_switcher_input, window, cx);
        cx.notify();
    }

    fn switch_to_workspace(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let target = normalize_workspace_path(&dir);
        if !target.is_dir() {
            let msg = tr_name(
                self.prefs.language,
                "workspace.missing_toast",
                &display_path(&target),
            );
            self.show_toast(FeedbackTone::Warning, msg, cx);
            cx.notify();
            return;
        }

        if self
            .folder_root
            .as_deref()
            .is_some_and(|cur| same_workspace_path(cur, &target))
        {
            self.folder_entries = scan_workspace_folder(&target);
            self.sidebar_open = true;
            self.sidebar_folder_expanded = true;
            self.overlay = OverlayKind::None;
            self.focus_tab(self.active_tab, window, cx);
            cx.notify();
            return;
        }

        self.snapshot_current_workspace_tabs();
        let (saved_tabs, saved_active) = self
            .prefs
            .workspace_session(&target)
            .map(|s| (s.open_tabs.clone(), s.active_file.clone()))
            .unwrap_or_default();

        // Keep any unsaved drafts intact so switching workspaces never loses edits.
        for i in (0..self.tabs.len()).rev() {
            if !self.tabs[i].is_dirty(cx) {
                self.tabs.remove(i);
            }
        }
        let kept_dirty = self.tabs.len();

        self.folder_root = Some(target.clone());
        self.folder_entries = scan_workspace_folder(&target);
        self.sidebar_open = true;
        self.sidebar_folder_expanded = true;
        self.sidebar_filter_input
            .update(cx, |i, cx| i.set_value("", window, cx));

        let mut restored_existing: Vec<PathBuf> = Vec::new();
        let mut first_restored_idx: Option<usize> = None;
        for p in saved_tabs {
            if self.tabs.len() >= MAX_OPEN_TABS {
                break;
            }
            if self.tabs.iter().any(|t| {
                t.path
                    .as_deref()
                    .is_some_and(|tp| Self::same_file_path(tp, &p))
            }) {
                restored_existing.push(p);
                continue;
            }
            if !p.is_file() {
                continue;
            }
            if let Ok(loaded) = read_markdown_file(&p) {
                if first_restored_idx.is_none() {
                    first_restored_idx = Some(self.tabs.len());
                }
                let title = Self::workspace_display_name(&p);
                self.push_tab_with_content(
                    NewTabArgs {
                        title,
                        path: Some(p.clone()),
                        file: Some(loaded.snapshot),
                        saved_sha256: None,
                        force_crlf: false,
                        content: loaded.text,
                        mode: ViewMode::LivePreview,
                        recovered: false,
                    },
                    window,
                    cx,
                );
                self.record_recent(&p, cx);
                restored_existing.push(p);
            }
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
        }

        let target_active_idx = saved_active
            .as_deref()
            .and_then(|ap| {
                self.tabs.iter().position(|t| {
                    t.path
                        .as_deref()
                        .is_some_and(|tp| Self::same_file_path(tp, ap))
                })
            })
            .or(first_restored_idx)
            .unwrap_or(0);
        self.active_tab = target_active_idx.min(self.tabs.len().saturating_sub(1));
        self.on_active_tab_changed(cx);
        self.tab_scroll.scroll_to_item(self.active_tab);

        let active_after = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.path.clone())
            .filter(|p| {
                restored_existing
                    .iter()
                    .any(|existing| Self::same_file_path(existing, p))
            });
        self.prefs
            .save_workspace_tabs(&target, restored_existing, active_after);
        if !self.preview {
            self.persist_prefs();
        }

        self.overlay = OverlayKind::None;
        self.dirty_since = Some(Instant::now());
        self.focus_tab(self.active_tab, window, cx);

        let ws_name = Self::workspace_display_name(&target);
        let msg = if kept_dirty > 0 {
            rust_i18n::t!(
                "workspace.switched_kept_dirty",
                locale = self.prefs.language.locale_code(),
                name = ws_name,
                count = kept_dirty
            )
            .to_string()
        } else {
            tr_name(self.prefs.language, "workspace.switched_toast", &ws_name)
        };
        self.show_toast(FeedbackTone::Info, msg, cx);
        cx.notify();
    }

    fn close_current_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot_current_workspace_tabs() && !self.preview {
            self.persist_prefs();
        }
        self.folder_root = None;
        self.folder_entries.clear();
        self.sidebar_filter_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.overlay = OverlayKind::None;
        self.dirty_since = Some(Instant::now());
        self.focus_tab(self.active_tab, window, cx);
        self.show_toast(
            FeedbackTone::Info,
            tr(self.prefs.language, "workspace.closed_toast"),
            cx,
        );
        cx.notify();
    }

    fn build_workspace_switcher_rows(
        &self,
        cx: &Context<Self>,
    ) -> Vec<(WorkspaceSession, bool, usize)> {
        let query = self.ws_switcher_input.read(cx).value().to_string();
        let trimmed = query.trim();

        let mut candidates: Vec<WorkspaceSession> = self.prefs.recent_workspaces.clone();
        if let Some(cur) = self.folder_root.as_deref()
            && !candidates
                .iter()
                .any(|ws| same_workspace_path(&ws.path, cur))
        {
            candidates.insert(
                0,
                WorkspaceSession {
                    path: normalize_workspace_path(cur),
                    open_tabs: Vec::new(),
                    active_file: None,
                },
            );
        }

        let live_tab_count = self.tabs.iter().filter(|t| t.path.is_some()).count();
        let mut scored: Vec<(u32, usize, WorkspaceSession, bool, usize)> = Vec::new();
        for (idx, ws) in candidates.into_iter().enumerate() {
            let is_current = self
                .folder_root
                .as_deref()
                .is_some_and(|cur| same_workspace_path(cur, &ws.path));
            let name = Self::workspace_display_name(&ws.path);
            let path_disp = display_path(&ws.path);
            if let Some(score) = match_workspace_query(&name, &path_disp, &query) {
                let tab_count = if is_current {
                    live_tab_count
                } else {
                    ws.open_tabs.len()
                };
                scored.push((score, idx, ws, is_current, tab_count));
            }
        }
        if !trimmed.is_empty() {
            scored.sort_by_key(|(score, idx, _, _, _)| (*score, *idx));
        }
        scored
            .into_iter()
            .map(|(_, _, ws, cur, count)| (ws, cur, count))
            .collect()
    }

    pub(super) fn can_open_external_paths(&self) -> bool {
        !self.save_prompt_open && !Self::is_blocking_overlay(&self.overlay)
    }

    pub fn open_external_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut opened = 0usize;
        let mut first_err: Option<String> = None;
        // A batch requested by Explorer should never repeatedly replace the same tab.
        let batch = paths.len() > 1;
        let has_files = paths.iter().any(|p| p.is_file());
        for p in paths {
            if p.is_dir() {
                if !has_files {
                    self.switch_to_workspace(p, window, cx);
                } else {
                    self.open_workspace_folder(p);
                }
            } else if p.is_file() {
                match self.open_file_in_batch(
                    &p,
                    self.prefs.external_open_readonly,
                    batch,
                    window,
                    cx,
                ) {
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
        self.open_file_in_batch(path, external_readonly, false, window, cx)
    }

    fn open_file_in_batch(
        &mut self,
        path: &Path,
        external_readonly: bool,
        batch: bool,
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
        let replace_single = !batch
            && !self.prefs.multi_tab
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
        if !self.prefs.multi_tab
            && self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| !t.is_dirty(cx))
        {
            self.tabs.remove(self.active_tab);
        }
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
            multiple: self.prefs.multi_tab,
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
                let _ = cx.update(|window, cx| {
                    ent.update(cx, |wb, cx| {
                        for p in paths {
                            if p.is_dir() {
                                wb.switch_to_workspace(p, window, cx);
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

    fn format_content_for_save(&self, source: String) -> String {
        match self.prefs.line_ending {
            LineEndingPref::Preserve => source,
            LineEndingPref::Lf if !source.contains("\r\n") => source,
            LineEndingPref::Lf => source.replace("\r\n", "\n"),
            LineEndingPref::Crlf => {
                crate::document::apply_line_ending(&source, crate::document::LineEnding::Crlf)
            }
        }
    }

    fn reload_tab_from_disk(&mut self, idx: usize, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.tabs.get(idx).and_then(|t| t.path.clone()) else {
            return false;
        };
        match read_markdown_file(&path) {
            Ok(loaded) => {
                if let Some(t) = self.tabs.get_mut(idx) {
                    t.writer.update(cx, |v, cx| {
                        v.replace_document_markdown_cx(&loaded.text, cx);
                    });
                    t.file = Some(loaded.snapshot);
                    t.saved = SavedText::new(loaded.text);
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
                true
            }
            Err(err) => {
                self.show_toast(FeedbackTone::Error, err.to_string(), cx);
                false
            }
        }
    }

    fn close_tab_request(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if tab.is_dirty(cx) {
            self.overlay = OverlayKind::CloseConfirm { tab_id: tab.id };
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
        self.tab_scroll.scroll_to_item(self.active_tab);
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
                    cursor_byte: c.editor.document.selection().head,
                    cursor_prose: c.uses_prose_canvas().then(|| c.prose.selection().head()),
                    draft_assets: tab.draft_assets.clone(),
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

    fn recovery_error(&mut self, err: &str, cx: &mut Context<Self>) {
        let msg = tr_name(self.prefs.language, "dialogs.recovery_failed", err);
        self.show_toast(FeedbackTone::Error, msg, cx);
    }

    fn maybe_flush_checkpoint(&mut self, cx: &mut Context<Self>) {
        if self.force_quit_confirmed {
            return;
        }
        let Some(recovery) = &mut self.recovery else {
            return;
        };
        if let Some(result) = recovery.poll() {
            if let Err(err) = result {
                self.recovery_error(&err, cx);
            }
            cx.notify();
        }
        let Some(since) = self.dirty_since else {
            return;
        };
        let now = Instant::now();
        let idle_ready = now.duration_since(since) >= Duration::from_millis(750);
        let max_interval = now.duration_since(self.last_checkpoint_at) >= Duration::from_secs(5);
        if idle_ready || max_interval {
            self.enqueue_checkpoint(cx);
        }
    }

    fn enqueue_checkpoint(&mut self, cx: &mut Context<Self>) {
        self.dirty_since = None;
        self.last_checkpoint_at = Instant::now();
        let journal = self.build_recovery_journal(cx);
        let revisions = self
            .tabs
            .iter()
            .zip(&journal.docs)
            .filter(|(_, doc)| doc.dirty)
            .map(|(tab, _)| (tab.id, tab.writer.read(cx).editor.document.revision()))
            .collect();
        if let Some(recovery) = &mut self.recovery
            && let Err(err) = recovery.enqueue(journal, revisions)
        {
            self.recovery_error(&err, cx);
        }
    }

    fn checkpoint_before_exit(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.preview && self.snapshot_current_workspace_tabs() {
            self.persist_prefs();
        }
        if self.recovery.is_none() {
            return !self.tabs.iter().any(|tab| tab.is_dirty(cx));
        }
        let journal = self.build_recovery_journal(cx);
        if let Some(recovery) = &mut self.recovery
            && let Err(err) = recovery.flush_sync(journal)
        {
            if self.overlay != OverlayKind::UpdateDialog
                && !self.tabs.iter().any(|tab| tab.is_dirty(cx))
            {
                self.overlay = OverlayKind::ExitConfirm;
            }
            self.recovery_error(&err, cx);
            return false;
        }
        true
    }

    fn discard_and_quit(&mut self, cx: &mut Context<Self>) {
        if !self.preview && self.snapshot_current_workspace_tabs() {
            self.persist_prefs();
        }
        if self.recovery.is_some() {
            let mut journal = self.build_recovery_journal(cx);
            journal.discard_edits();
            if let Some(recovery) = &mut self.recovery
                && let Err(err) = recovery.flush_sync(journal)
            {
                self.recovery_error(&err, cx);
                return;
            }
        }
        self.force_quit_confirmed = true;
        cx.quit();
    }

    fn quit_with_session(&mut self, cx: &mut Context<Self>) {
        if self.checkpoint_before_exit(cx) {
            self.force_quit_confirmed = true;
            cx.quit();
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
        self.snapshot_current_workspace_tabs();
        self.persist_prefs();

        if self.force_quit_confirmed {
            return true;
        }
        if self.save_prompt_open {
            return false;
        }
        let dirty_count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
        if dirty_count == 0 {
            self.checkpoint_before_exit(cx)
        } else {
            self.overlay = OverlayKind::ExitConfirm;
            cx.notify();
            false
        }
    }

    pub fn request_quit(&mut self, cx: &mut Context<Self>) {
        if self.save_prompt_open {
            return;
        }
        let dirty_count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
        if dirty_count == 0 {
            self.quit_with_session(cx);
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

    // ---- Online Updates ----

    fn start_update_check(&mut self, manual: bool, force_recheck: bool, cx: &mut Context<Self>) {
        if !manual
            && (!self.prefs.auto_check_updates || !matches!(self.update_state, UpdateState::Idle))
        {
            return;
        }
        if self.update_state.join_check(manual)
            || matches!(self.update_state, UpdateState::Downloading { .. })
        {
            if manual {
                self.overlay = OverlayKind::UpdateDialog;
                cx.notify();
            }
            return;
        }
        if !force_recheck
            && manual
            && matches!(
                self.update_state,
                UpdateState::Available(_) | UpdateState::ReadyToInstall(_)
            )
        {
            self.overlay = OverlayKind::UpdateDialog;
            cx.notify();
            return;
        }

        self.update_state = UpdateState::Checking { manual };
        if manual {
            self.update_scroll.set_offset(point(px(0.0), px(0.0)));
            self.overlay = OverlayKind::UpdateDialog;
        }
        cx.notify();

        let install_kind = self.install_kind;
        let ent = cx.entity();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { check_latest_release(install_kind) })
                .await;
            cx.update(|cx| {
                ent.update(cx, |wb, cx| {
                    let record_epoch = matches!(res, Ok(_) | Err(UpdateError::NoReleaseYet));
                    if record_epoch && !wb.preview {
                        wb.prefs.last_update_check_epoch = now_epoch_secs();
                        wb.persist_prefs();
                    }

                    if let Some(version) = wb.update_state.finish_check(
                        res,
                        wb.prefs.skipped_update_version.as_deref(),
                        wb.prefs.language,
                    ) {
                        wb.show_toast(
                            FeedbackTone::Info,
                            tr_name(wb.prefs.language, "update.toast_available", &version),
                            cx,
                        );
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn start_update_download(&mut self, release: ReleaseInfo, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateState::Downloading { .. }) {
            return;
        }
        let total_hint = release.package_asset.as_ref().map_or(0, |a| a.size);
        let progress = DownloadProgress::new(total_hint);
        self.update_state = UpdateState::Downloading {
            release: release.clone(),
            progress: progress.clone(),
        };
        cx.notify();

        let ent_tick = cx.entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let keep_going = cx.update(|cx| {
                    ent_tick.update(cx, |wb, cx| {
                        if matches!(wb.update_state, UpdateState::Downloading { .. }) {
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                });
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        let ent = cx.entity();
        cx.spawn(async move |_, cx| {
            let release_bg = release.clone();
            let progress_bg = progress.clone();
            let res = cx
                .background_executor()
                .spawn(async move { download_and_stage_update(&release_bg, &progress_bg) })
                .await;
            cx.update(|cx| {
                ent.update(cx, |wb, cx| {
                    match res {
                        Ok(staged) => {
                            let ver_str = staged.release.version.to_string();
                            wb.update_state = UpdateState::ReadyToInstall(staged);
                            if !matches!(wb.overlay, OverlayKind::UpdateDialog) {
                                wb.show_toast(
                                    FeedbackTone::Success,
                                    tr_name(wb.prefs.language, "update.toast_ready", &ver_str),
                                    cx,
                                );
                            }
                        }
                        Err(UpdateError::Cancelled) => {
                            wb.update_state = UpdateState::Available(release);
                        }
                        Err(err) => {
                            wb.update_state = UpdateState::Error {
                                message: err.localized(wb.prefs.language),
                                release: Some(release),
                            };
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn apply_staged_update(
        &mut self,
        save_dirty_first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let UpdateState::ReadyToInstall(staged) = self.update_state.clone() else {
            return;
        };
        if save_dirty_first {
            self.save_dirty_tabs(AfterSave::Update, window, cx);
            return;
        }

        let b = window.bounds();
        self.prefs.window_width = f32::from(b.size.width).clamp(800.0, 2400.0);
        self.prefs.window_height = f32::from(b.size.height).clamp(560.0, 1600.0);
        self.snapshot_current_workspace_tabs();
        self.persist_prefs();
        if !self.checkpoint_before_exit(cx) {
            return;
        }

        match launch_staged_update(&staged) {
            Ok(()) => {
                self.force_quit_confirmed = true;
                cx.quit();
            }
            Err(err) => {
                let msg = err.localized(self.prefs.language);
                self.update_state = UpdateState::Error {
                    message: msg.clone(),
                    release: Some(staged.release),
                };
                self.show_toast(FeedbackTone::Error, msg, cx);
                cx.notify();
            }
        }
    }

    fn render_update_dialog(
        &self,
        pal: Palette,
        vp_h: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.prefs.language;
        let ent = cx.entity();
        let dirty_count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
        let mode_lbl = match self.install_kind {
            InstallKind::Installer => tr(lang, "settings.install_mode_installer"),
            InstallKind::Portable => tr(lang, "settings.install_mode_portable"),
        };

        let target_release: Option<&ReleaseInfo> = match &self.update_state {
            UpdateState::Available(r) | UpdateState::Downloading { release: r, .. } => Some(r),
            UpdateState::ReadyToInstall(s) => Some(&s.release),
            UpdateState::Error { release, .. } => release.as_ref(),
            _ => None,
        };

        let mut header_card = div()
            .w_full()
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::hsla(pal.surface))
            .border_1()
            .border_color(Palette::hsla_alpha(pal.border, 0.7))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::hsla(pal.ink))
                            .child(format!("MarkType v{CURRENT_VERSION}")),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(999.0))
                            .bg(Palette::hsla_alpha(pal.border, 0.55))
                            .text_size(px(11.5))
                            .text_color(Palette::hsla(pal.muted))
                            .child(mode_lbl),
                    ),
            );

        if let Some(rel) = target_release {
            let mut right_meta = div().flex().items_center().gap(px(6.0)).child(
                div()
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(999.0))
                    .bg(Palette::hsla_alpha(pal.accent, 0.14))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(Palette::hsla(pal.accent))
                    .child(format!("→ v{}", rel.version)),
            );
            if let Some(date) = &rel.published_at {
                right_meta = right_meta.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(Palette::hsla(pal.muted))
                        .child(date.clone()),
                );
            }
            header_card = header_card.child(right_meta);
        }

        let mut dlg = UiDialog::new("update-dlg", tr(lang, "update.dialog_title"), pal)
            .width(540.0)
            .on_dismiss({
                let ent = ent.clone();
                move |_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.overlay = OverlayKind::None;
                        cx.notify();
                    });
                }
            })
            .child(header_card);

        let notes_max_h = (vp_h - 330.0).clamp(110.0, 210.0);
        let render_notes_box = |rel: &ReleaseInfo| {
            let notes_text = if rel.notes.is_empty() {
                tr(lang, "update.no_notes")
            } else {
                rel.notes.clone()
            };
            let list = div()
                .id("update-notes-scroll")
                .w_full()
                .max_h(px(notes_max_h))
                .overflow_y_scroll()
                .track_scroll(&self.update_scroll)
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(Palette::hsla(pal.surface))
                .border_1()
                .border_color(Palette::hsla_alpha(pal.border, 0.6))
                .text_size(px(13.0))
                .line_height(px(19.5))
                .text_color(Palette::hsla(pal.ink))
                .child(notes_text);

            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Palette::hsla(pal.muted))
                        .child(tr(lang, "update.release_notes")),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .child(list)
                        .vertical_scrollbar(&self.update_scroll),
                )
        };

        match &self.update_state {
            UpdateState::Idle | UpdateState::Checking { .. } => {
                if matches!(self.update_state, UpdateState::Checking { .. }) {
                    dlg = dlg.child(UiInlineNotice::new(
                        FeedbackTone::Info,
                        tr(lang, "update.checking"),
                        pal,
                    ));
                }
                dlg = dlg.footer_action(
                    UiButton::new("upd-close", tr(lang, "dialogs.close"), pal)
                        .tone(ButtonTone::Secondary)
                        .on_click({
                            let ent = ent.clone();
                            move |_, _, cx| {
                                ent.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    cx.notify();
                                });
                            }
                        }),
                );
            }
            UpdateState::UpToDate { checked_at } => {
                dlg = dlg
                    .child(UiInlineNotice::new(
                        FeedbackTone::Success,
                        tr(lang, "update.up_to_date"),
                        pal,
                    ))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(Palette::hsla(pal.muted))
                            .child(format!(
                                "{}  ·  {}",
                                tr_name(lang, "update.up_to_date_detail", CURRENT_VERSION),
                                tr_name(lang, "update.checked_at", checked_at)
                            )),
                    )
                    .footer_action(
                        UiButton::new("upd-open-rel", tr(lang, "update.open_release_page"), pal)
                            .tone(ButtonTone::Ghost)
                            .icon(IconName::ExternalLink)
                            .on_click(|_, _, cx| cx.open_url(RELEASES_PAGE_URL)),
                    )
                    .footer_action(
                        UiButton::new("upd-recheck", tr(lang, "update.recheck_btn"), pal)
                            .tone(ButtonTone::Secondary)
                            .editor_icon("refresh")
                            .on_click({
                                let ent = ent.clone();
                                move |_, _, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.start_update_check(true, true, cx);
                                    });
                                }
                            }),
                    )
                    .footer_action(
                        UiButton::new("upd-done", tr(lang, "dialogs.close"), pal)
                            .tone(ButtonTone::Primary)
                            .on_click({
                                let ent = ent.clone();
                                move |_, _, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.overlay = OverlayKind::None;
                                        cx.notify();
                                    });
                                }
                            }),
                    );
            }
            UpdateState::NoReleaseYet => {
                dlg = dlg
                    .child(UiInlineNotice::new(
                        FeedbackTone::Info,
                        tr(lang, "update.no_release"),
                        pal,
                    ))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(Palette::hsla(pal.muted))
                            .child(tr_name(lang, "update.no_release_detail", GITHUB_REPO)),
                    )
                    .footer_action(
                        UiButton::new("upd-open-rel", tr(lang, "update.open_release_page"), pal)
                            .tone(ButtonTone::Ghost)
                            .icon(IconName::ExternalLink)
                            .on_click(|_, _, cx| cx.open_url(RELEASES_PAGE_URL)),
                    )
                    .footer_action(
                        UiButton::new("upd-recheck", tr(lang, "update.recheck_btn"), pal)
                            .tone(ButtonTone::Secondary)
                            .editor_icon("refresh")
                            .on_click({
                                let ent = ent.clone();
                                move |_, _, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.start_update_check(true, true, cx);
                                    });
                                }
                            }),
                    )
                    .footer_action(
                        UiButton::new("upd-done", tr(lang, "dialogs.close"), pal)
                            .tone(ButtonTone::Primary)
                            .on_click({
                                let ent = ent.clone();
                                move |_, _, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.overlay = OverlayKind::None;
                                        cx.notify();
                                    });
                                }
                            }),
                    );
            }
            UpdateState::Available(release) => {
                let ver_str = release.version.to_string();
                let auto_install_ok = cfg!(target_os = "windows")
                    && release.package_asset.is_some()
                    && release.sha256_asset.is_some();
                let pkg_size_str = release
                    .package_asset
                    .as_ref()
                    .filter(|a| a.size > 0)
                    .map(|a| format!(" ({})", format_bytes(a.size)))
                    .unwrap_or_default();

                dlg = dlg
                    .child(
                        div().flex().items_center().justify_between().child(
                            div()
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(Palette::hsla(pal.ink))
                                .child(format!(
                                    "{}{}",
                                    tr_name(lang, "update.available_title", &ver_str),
                                    pkg_size_str
                                )),
                        ),
                    )
                    .child(render_notes_box(release));

                if !auto_install_ok {
                    dlg = dlg.child(UiInlineNotice::new(
                        FeedbackTone::Warning,
                        tr(lang, "update.package_missing_manual"),
                        pal,
                    ));
                }

                let skip_ver = ver_str.clone();
                let rel_url = release.html_url.clone();
                let rel_dl = release.clone();
                dlg = dlg.footer_action(
                    UiButton::new("upd-skip", tr(lang, "update.skip_version"), pal)
                        .tone(ButtonTone::Ghost)
                        .on_click({
                            let ent = ent.clone();
                            move |_, _, cx| {
                                ent.update(cx, |wb, cx| {
                                    wb.prefs.skipped_update_version = Some(skip_ver.clone());
                                    wb.persist_prefs();
                                    wb.update_state = UpdateState::Idle;
                                    wb.overlay = OverlayKind::None;
                                    cx.notify();
                                });
                            }
                        }),
                );
                if auto_install_ok {
                    let open_url = rel_url.clone();
                    dlg = dlg
                        .footer_action(
                            UiButton::new(
                                "upd-open-rel",
                                tr(lang, "update.open_release_page"),
                                pal,
                            )
                            .tone(ButtonTone::Secondary)
                            .icon(IconName::ExternalLink)
                            .on_click(move |_, _, cx| cx.open_url(&open_url)),
                        )
                        .footer_action(
                            UiButton::new("upd-dl", tr(lang, "update.download_btn"), pal)
                                .tone(ButtonTone::Primary)
                                .icon(IconName::ArrowDown)
                                .on_click({
                                    let ent = ent.clone();
                                    move |_, _, cx| {
                                        ent.update(cx, |wb, cx| {
                                            wb.start_update_download(rel_dl.clone(), cx);
                                        });
                                    }
                                }),
                        );
                } else {
                    dlg = dlg.footer_action(
                        UiButton::new(
                            "upd-open-rel-primary",
                            tr(lang, "update.open_release_page"),
                            pal,
                        )
                        .tone(ButtonTone::Primary)
                        .icon(IconName::ExternalLink)
                        .on_click(move |_, _, cx| cx.open_url(&rel_url)),
                    );
                }
            }
            UpdateState::Downloading { release, progress } => {
                let (downloaded, total) = progress.snapshot();
                let frac = if total > 0 {
                    (downloaded as f32 / total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let pct = (frac * 100.0).round() as u32;
                let bytes_lbl = if total > 0 {
                    format!(
                        "{} / {} ({pct}%)",
                        format_bytes(downloaded),
                        format_bytes(total)
                    )
                } else {
                    format_bytes(downloaded)
                };

                let progress_block = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(13.0))
                            .child(
                                div()
                                    .text_color(Palette::hsla(pal.ink))
                                    .child(tr(lang, "update.downloading")),
                            )
                            .child(div().text_color(Palette::hsla(pal.muted)).child(bytes_lbl)),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(8.0))
                            .rounded(px(999.0))
                            .bg(Palette::hsla_alpha(pal.border, 0.5))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui_kit::relative(frac))
                                    .rounded(px(999.0))
                                    .bg(Palette::hsla(pal.accent)),
                            ),
                    );

                let prog_cancel = progress.clone();
                dlg = dlg
                    .child(progress_block)
                    .child(render_notes_box(release))
                    .footer_action(
                        UiButton::new("upd-cancel", tr(lang, "update.cancel_download"), pal)
                            .tone(ButtonTone::Ghost)
                            .on_click(move |_, _, _| {
                                prog_cancel.request_cancel();
                            }),
                    )
                    .footer_action(
                        UiButton::new("upd-bg", tr(lang, "update.background_btn"), pal)
                            .tone(ButtonTone::Primary)
                            .on_click({
                                let ent = ent.clone();
                                move |_, _, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.overlay = OverlayKind::None;
                                        cx.notify();
                                    });
                                }
                            }),
                    );
            }
            UpdateState::ReadyToInstall(staged) => {
                let desc_key = match staged.install_kind {
                    InstallKind::Installer => "update.ready_desc_installer",
                    InstallKind::Portable => "update.ready_desc_portable",
                };
                dlg = dlg
                    .child(UiInlineNotice::new(
                        FeedbackTone::Success,
                        tr(lang, "update.ready_title"),
                        pal,
                    ))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(19.0))
                            .text_color(Palette::hsla(pal.muted))
                            .child(tr(lang, desc_key)),
                    )
                    .child(render_notes_box(&staged.release));

                if dirty_count > 0 {
                    dlg = dlg.child(UiInlineNotice::new(
                        FeedbackTone::Warning,
                        tr_count(
                            lang,
                            if self.recovery.is_some() {
                                "update.dirty_warning"
                            } else {
                                "dialogs.no_recovery"
                            },
                            dirty_count,
                        ),
                        pal,
                    ));
                }

                dlg = dlg.footer_action(
                    UiButton::new("upd-later", tr(lang, "update.install_later"), pal)
                        .tone(ButtonTone::Ghost)
                        .on_click({
                            let ent = ent.clone();
                            move |_, _, cx| {
                                ent.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    cx.notify();
                                });
                            }
                        }),
                );
                if dirty_count > 0 {
                    if self.recovery.is_some() {
                        dlg = dlg.footer_action(
                            UiButton::new(
                                "upd-keep-drafts",
                                tr(lang, "update.keep_drafts_update"),
                                pal,
                            )
                            .tone(ButtonTone::Secondary)
                            .on_click({
                                let ent = ent.clone();
                                move |_, w, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.apply_staged_update(false, w, cx);
                                    });
                                }
                            }),
                        );
                    }
                    dlg = dlg.footer_action(
                        UiButton::new("upd-save-all", tr(lang, "update.save_all_update"), pal)
                            .tone(ButtonTone::Primary)
                            .on_click({
                                let ent = ent.clone();
                                move |_, w, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.apply_staged_update(true, w, cx);
                                    });
                                }
                            }),
                    );
                } else {
                    dlg = dlg.footer_action(
                        UiButton::new("upd-restart", tr(lang, "update.restart_install"), pal)
                            .tone(ButtonTone::Primary)
                            .on_click({
                                let ent = ent.clone();
                                move |_, w, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.apply_staged_update(false, w, cx);
                                    });
                                }
                            }),
                    );
                }
            }
            UpdateState::Error { message, release } => {
                let rel_url = release
                    .as_ref()
                    .map(|r| r.html_url.clone())
                    .unwrap_or_else(|| RELEASES_PAGE_URL.to_owned());
                let retry_rel = release.clone();
                dlg = dlg
                    .child(UiInlineNotice::new(
                        FeedbackTone::Error,
                        message.clone(),
                        pal,
                    ))
                    .footer_action(
                        UiButton::new("upd-open-rel", tr(lang, "update.open_release_page"), pal)
                            .tone(ButtonTone::Ghost)
                            .icon(IconName::ExternalLink)
                            .on_click(move |_, _, cx| cx.open_url(&rel_url)),
                    )
                    .footer_action(
                        UiButton::new("upd-close", tr(lang, "dialogs.close"), pal)
                            .tone(ButtonTone::Secondary)
                            .on_click({
                                let ent = ent.clone();
                                move |_, _, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.overlay = OverlayKind::None;
                                        cx.notify();
                                    });
                                }
                            }),
                    )
                    .footer_action(
                        UiButton::new("upd-retry", tr(lang, "update.retry_btn"), pal)
                            .tone(ButtonTone::Primary)
                            .editor_icon("refresh")
                            .on_click({
                                let ent = ent.clone();
                                move |_, _, cx| {
                                    ent.update(cx, |wb, cx| {
                                        if let Some(rel) = retry_rel.clone() {
                                            wb.start_update_download(rel, cx);
                                        } else {
                                            wb.start_update_check(true, true, cx);
                                        }
                                    });
                                }
                            }),
                    );
            }
        }

        dlg
    }

    // ---- Find & Replace ----

    fn open_find(&mut self, with_replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            self.find.scope = None;
        }
        self.find.open = true;
        self.find.show_replace = with_replace;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let w = tab.writer.read(cx);
            let selected = w.selected_plain_text();
            if self.find.scope.is_none() && !selected.is_empty() && !selected.contains('\n') {
                self.find.query = selected.clone();
                self.find_query_input
                    .update(cx, |inp, cx| inp.set_value(selected, window, cx));
            } else if selected.contains('\n') && self.find.scope.is_none() {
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
        self.reveal_find_match(cx);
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
        let version = tab.search_version(cx);
        self.find.match_version = Some(version);
        let (_, is_prose, cur_rev) = version;
        if self
            .find
            .stale_scope(is_prose, cur_rev, tab.search_extent(cx))
        {
            self.find.matches.clear();
            self.find.active_match = None;
            self.find.regex_error = Some(tr(self.prefs.language, "find.stale_scope"));
            tab.writer.update(cx, |v, cx| v.clear_search_highlights(cx));
            cx.notify();
            return;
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
            let res = find_matches(
                src,
                &self.find.query,
                self.find.options.clone(),
                scope_r.as_ref(),
            );
            self.find.regex_error = res.error;
            self.find.matches = res.matches;
        }
        self.refresh_find_selection(true, cx);
        cx.notify();
    }

    fn refresh_find_selection(&mut self, ranges_changed: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let writer = tab.writer.read(cx);
        let matches = &self.find.matches;
        if writer.uses_prose_canvas() {
            let sel = writer.prose.selection();
            self.find.active_match =
                selected_or_next_match(matches, sel.from()..sel.to(), sel.head());
            return;
        }
        let sel = writer.editor.selection();
        self.find.active_match = selected_or_next_match(matches, sel.range(), sel.head);
        let active = self.find.active_match.map(|i| matches[i].clone());
        if ranges_changed || active != writer.active_search_match {
            tab.writer.update(cx, |writer, cx| {
                if ranges_changed {
                    writer.search_highlights.clone_from(matches);
                }
                writer.active_search_match = active;
                cx.notify();
            });
        }
    }

    fn matches_are_current(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(tab) = self.tabs.get(self.active_tab)
            && self.find.match_version == Some(tab.search_version(cx))
        {
            return true;
        }
        self.refresh_find_matches(cx);
        false
    }

    fn step_find_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.matches_are_current(cx) {
            return;
        }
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
        self.reveal_find_match(cx);
    }

    fn reveal_find_match(&self, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Some(target) = self
            .find
            .active_match
            .and_then(|index| self.find.matches.get(index))
            .cloned()
        else {
            return;
        };
        tab.writer.update(cx, |v, cx| {
            if v.uses_prose_canvas() {
                v.select_visual_match_cx(target, cx);
            } else {
                v.select_source_highlight(Some(target), cx);
            }
        });
        cx.notify();
    }

    fn replace_current_match(&mut self, cx: &mut Context<Self>) {
        if !self.matches_are_current(cx) {
            return;
        }
        let Some(m) = self
            .find
            .active_match
            .and_then(|i| self.find.matches.get(i))
            .cloned()
        else {
            return;
        };
        let Ok(re) = compile_pattern(&self.find.query, self.find.options.clone()) else {
            return;
        };
        let rep = &self.find.replacement;
        let regex = self.find.options.regex;
        let scope = self.find.scope.as_ref().map(|(_, _, r)| r);
        let tab = &self.tabs[self.active_tab];
        let before = tab.search_extent(cx);
        tab.writer.update(cx, |v, cx| {
            if v.read_only {
                return;
            }
            if v.uses_prose_canvas() {
                let ranges = std::slice::from_ref(&m);
                if regex {
                    if let Some(expanded) = v.prose.expand_visual_matches(&re, ranges, rep) {
                        v.replace_visual_ranges_cx(ranges, &expanded[0], cx);
                    }
                } else {
                    v.replace_visual_ranges_cx(ranges, rep, cx);
                }
            } else if let Some(expanded) =
                crate::search::expand_scoped_match(&re, v.markdown_source(), scope, &m, rep, regex)
            {
                v.replace_source_range_cx(m, &expanded, cx);
            }
        });
        self.find
            .after_replace(before, tab.search_extent(cx), tab.search_version(cx).2);
        self.refresh_find_matches(cx);
        self.reveal_find_match(cx);
    }

    fn replace_all_matches(&mut self, cx: &mut Context<Self>) {
        if !self.matches_are_current(cx) || self.find.matches.is_empty() {
            return;
        }
        let Ok(re) = compile_pattern(&self.find.query, self.find.options.clone()) else {
            return;
        };
        let rep = &self.find.replacement;
        let regex = self.find.options.regex;
        let matches = &self.find.matches;
        let scope = self.find.scope.as_ref().map(|(_, _, r)| r);
        let mut replaced_n = 0usize;
        let tab = &self.tabs[self.active_tab];
        let before = tab.search_extent(cx);
        tab.writer.update(cx, |v, cx| {
            if v.read_only {
                return;
            }
            if v.uses_prose_canvas() {
                if regex {
                    if let Some(expanded) = v.prose.expand_visual_matches(&re, matches, rep)
                        && v.prose.replace_visual_matches_expanded(matches, &expanded)
                    {
                        replaced_n = matches.len();
                        v.finish_visual_replace_cx(cx);
                    }
                } else if v.replace_visual_ranges_cx(matches, rep, cx) {
                    replaced_n = matches.len();
                }
            } else if let Some((out, _, count)) =
                crate::search::replace_scoped_text(v.markdown_source(), &re, rep, regex, scope)
            {
                let source = v.editor.snapshot();
                v.replace_source_all_with_baseline_cx(&source.source, &out, cx);
                replaced_n = count;
            }
        });
        self.find
            .after_replace(before, tab.search_extent(cx), tab.search_version(cx).2);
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
        if self.export.running {
            self.overlay = OverlayKind::Export;
            cx.notify();
            return;
        }
        self.sync_export_templates();
        self.export.format = fmt;
        self.export.source_id = None;
        if self.export.previous_source.is_none()
            && (self.export.last_output.is_some() || self.export.error.is_some())
        {
            self.export.previous_source = Some(self.export.source_label.clone());
        }
        self.export.typst_status = crate::export::typst::runner::detect_typst();
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.export.source_id = Some(tab.id);
            self.export.source_label = tab.document_identity(cx);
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
        if self.export.running {
            return;
        }
        let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == self.export.source_id)
        else {
            self.export.error = Some(tr(self.prefs.language, "export.source_closed"));
            cx.notify();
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
        let doc_dir = tab.writer.read(cx).base_dir.clone();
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
                    wb.export.previous_source = None;
                    wb.export.error = None;
                    wb.export.warning = None;
                    wb.export.last_output = None;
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
                            let report = export_to_html_with_report(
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
                                &dest_bg,
                            );
                            write_atomic_file(&dest_bg, report.html.as_bytes()).map_err(|e| e.to_string())?;
                            let count = report.warnings.len();
                            let mut logs = report.warnings;
                            logs.push(dest_bg.display().to_string());
                            Ok((logs, count))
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
                        .map(|r| (r.logs, r.warning_count)),
                    }
                })
                .await;

            let _ = cx.update(|_, cx| {
                ent.update(cx, |wb, cx| {
                    wb.export.running = false;
                    match result {
                        Ok((logs, warnings)) => {
                            wb.export.logs = logs;
                            wb.export.last_output = Some(dest.clone());
                            if warnings > 0 {
                                let msg = if english_export {
                                    format!("Exported with {warnings} warning(s). See Export for details.")
                                } else {
                                    format!("导出完成，有 {warnings} 条警告。请在导出窗口查看详情。")
                                };
                                wb.export.warning = Some(format!("{}\n{}", dest.display(), msg));
                                wb.show_toast(FeedbackTone::Warning, msg, cx);
                                return;
                            }
                            let msg = if wb.prefs.language.is_english() {
                                format!("Export complete: {}", dest.display())
                            } else {
                                format!("导出完成：{}", dest.display())
                            };
                            wb.show_toast(FeedbackTone::Success, msg, cx);
                        }
                        Err(err) => {
                            let msg = if english_export {
                                "Export failed. Open Export for details."
                            } else {
                                "导出失败，请在导出窗口查看原因。"
                            };
                            wb.export.error = Some(format!("{}\n{}", dest.display(), err));
                            wb.export.logs.clear();
                            wb.show_toast(FeedbackTone::Error, msg, cx);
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
            self.toc_resizing = None;
            self.toc_resize_hover = false;
        } else {
            self.toc_narrow_open = !self.toc_narrow_open;
        }
        cx.notify();
    }

    fn set_toc_position(&mut self, pos: TocPosition, cx: &mut Context<Self>) {
        if self.prefs.toc_position != pos {
            self.prefs.toc_position = pos;
            self.toc_hover = false;
            self.toc_resizing = None;
            self.toc_resize_hover = false;
            self.persist_prefs();
            cx.notify();
        }
    }

    fn finish_toc_resize(&mut self, cx: &mut Context<Self>) {
        if self.toc_resizing.take().is_some() {
            self.prefs.toc_width = self.prefs.toc_width.clamp(MIN_TOC_WIDTH, MAX_TOC_WIDTH);
            self.persist_prefs();
            cx.notify();
        }
    }

    fn finish_sidebar_resize(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_resizing.take().is_some() {
            self.prefs.sidebar_width = self
                .prefs
                .sidebar_width
                .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
            self.persist_prefs();
            cx.notify();
        }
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

    fn build_command_palette_rows(&self, cx: &Context<Self>) -> Vec<(String, String, UiCb)> {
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
            .to_string()
            .to_ascii_lowercase();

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
                            clamp_sidebar_width(wb.prefs.sidebar_width, vp_w) + 6.0
                        } else {
                            0.0
                        };
                        let canvas_w = vp_w - sb_w;
                        wb.toggle_toc(canvas_w >= 1040.0, cx);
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

        let mut filtered: Vec<(String, String, UiCb)> = rows
            .into_iter()
            .filter(|(l, _, _)| query.is_empty() || l.to_ascii_lowercase().contains(&query))
            .collect();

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
            if !query.is_empty()
                && !label.to_ascii_lowercase().contains(&query)
                && !path_disp.to_ascii_lowercase().contains(&query)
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
                let canvas_conflict = super::reserved_shortcut(&binding);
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
                } else if let Some(action) = canvas_conflict {
                    let msg = if english {
                        format!("Shortcut `{binding}` is reserved by {action}")
                    } else {
                        format!("快捷键 `{binding}` 已绑定到 {action}")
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

        if matches!(self.overlay, OverlayKind::WorkspaceSwitcher) {
            let rows = self.build_workspace_switcher_rows(cx);
            let count = rows.len();
            let query_empty = self.ws_switcher_input.read(cx).value().trim().is_empty();
            match ev.keystroke.key.as_str() {
                "escape" => {
                    self.overlay = OverlayKind::None;
                    self.focus_tab(self.active_tab, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
                "up" if count > 0 => {
                    let cur = self.ws_switcher_selected.min(count - 1);
                    self.ws_switcher_selected = if cur == 0 { count - 1 } else { cur - 1 };
                    self.ws_switcher_scroll
                        .scroll_to_item(self.ws_switcher_selected);
                    cx.stop_propagation();
                    cx.notify();
                }
                "down" if count > 0 => {
                    let cur = self.ws_switcher_selected.min(count - 1);
                    self.ws_switcher_selected = (cur + 1) % count;
                    self.ws_switcher_scroll
                        .scroll_to_item(self.ws_switcher_selected);
                    cx.stop_propagation();
                    cx.notify();
                }
                "enter" => {
                    cx.stop_propagation();
                    if count > 0 {
                        let idx = self.ws_switcher_selected.min(count - 1);
                        let target = rows[idx].0.path.clone();
                        self.switch_to_workspace(target, window, cx);
                    } else if query_empty {
                        self.overlay = OverlayKind::None;
                        self.prompt_open_folder(window, cx);
                        cx.notify();
                    }
                }
                "delete" if query_empty && count > 0 => {
                    let idx = self.ws_switcher_selected.min(count - 1);
                    if !rows[idx].1 {
                        let target = rows[idx].0.path.clone();
                        if self.prefs.remove_workspace(&target) && !self.preview {
                            self.persist_prefs();
                        }
                        let new_count = count - 1;
                        self.ws_switcher_selected =
                            self.ws_switcher_selected.min(new_count.saturating_sub(1));
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
                _ => {}
            }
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
        } else if Self::is_popup_menu(&self.overlay)
            && !matches!(
                ev.keystroke.key.as_str(),
                "control" | "shift" | "alt" | "meta" | "super" | "platform" | "fn" | "capslock"
            )
        {
            self.overlay = OverlayKind::None;
            cx.notify();
        }
    }

    fn is_popup_menu(overlay: &OverlayKind) -> bool {
        matches!(
            overlay,
            OverlayKind::FileMenu
                | OverlayKind::TabListMenu
                | OverlayKind::TabContextMenu { .. }
                | OverlayKind::EditorContextMenu(_)
        )
    }

    fn wrap_popup_menu(&self, positioned_menu: Div, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id("popup-menu-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, _, _, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, _, _, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|wb, _, _, cx| {
                    wb.overlay = OverlayKind::None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|wb, _, _, cx| {
                wb.overlay = OverlayKind::None;
                cx.notify();
            }))
            .child(positioned_menu)
    }

    fn is_blocking_overlay(overlay: &OverlayKind) -> bool {
        matches!(
            overlay,
            OverlayKind::CommandPalette
                | OverlayKind::WorkspaceSwitcher
                | OverlayKind::ShortcutsHelp
                | OverlayKind::Settings(_)
                | OverlayKind::Export
                | OverlayKind::LinkDialog
                | OverlayKind::Lightbox(_)
                | OverlayKind::CloseConfirm { .. }
                | OverlayKind::ExitConfirm
                | OverlayKind::ConflictDialog { .. }
                | OverlayKind::UpdateDialog
        )
    }

    fn any_modal_input_focused(&self, window: &Window, cx: &App) -> bool {
        let inputs = [
            &self.cmd_palette_input,
            &self.ws_switcher_input,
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

fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn system_open_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path.to_path_buf()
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
            let lc = c.source_position();
            let headings = c.cached_headings();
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
                None,
                false,
                false,
                Rc::default(),
                None,
                false,
                DocumentStats::default(),
            )
        };

        let vp_size = window.viewport_size();
        let vp_w = f32::from(vp_size.width);
        let vp_h = f32::from(vp_size.height);
        let ui_sz = f32::from(self.prefs.ui_scale) + 0.5;
        let sidebar_w = clamp_sidebar_width(self.prefs.sidebar_width, vp_w);
        let right_w = vp_w
            - if self.sidebar_open {
                sidebar_w + 6.0
            } else {
                0.0
            };
        let bar_w = if cfg!(target_os = "macos") {
            right_w.max(240.0)
        } else {
            (right_w - 108.0).max(240.0)
        };
        let show_inline_tabs = self.prefs.multi_tab || self.tabs.len() >= 2;
        // Only reposition on a shrink, so an ordinary repaint never undoes manual scrolling.
        if show_inline_tabs && bar_w < self.last_tab_bar_width {
            self.tab_scroll.scroll_to_item(self.active_tab);
        }
        self.last_tab_bar_width = bar_w;
        let canvas_w = right_w;
        let wide_canvas = canvas_w >= 1040.0;
        let has_headings = !toc_headings.is_empty();
        let wide_toc_open = has_headings && wide_canvas && self.toc_pinned;
        let toc_open = wide_toc_open || (has_headings && !wide_canvas && self.toc_narrow_open);

        let menu_open = self.overlay == OverlayKind::FileMenu;
        let open_tabs =
            if show_inline_tabs || self.sidebar_open || self.overlay == OverlayKind::TabListMenu {
                self.build_open_tab_summaries(cx)
            } else {
                Vec::new()
            };
        let tab_count = self.tabs.len();

        let title_center: AnyElement = if show_inline_tabs {
            // ScrollHandle indexes direct children. Keep one child per tab, including its separator.
            let mut strip = div()
                .flex()
                .items_center()
                .h_full()
                .gap(px(0.0))
                .pl(px(6.0))
                .pr(px(2.0));
            let inactive_text_rgb = mix_rgb(pal.ink, pal.muted, 0.65);

            for (idx, tab) in open_tabs.iter().enumerate() {
                let active = tab.active;
                let dirty = tab.dirty;
                let tab_ro = tab.read_only;
                let hovered = self.hovered_tab == Some(tab.id);
                let next_active_or_hovered = open_tabs
                    .get(idx + 1)
                    .is_some_and(|nt| nt.active || self.hovered_tab == Some(nt.id));
                let tab_id = tab.id;
                let title = tab.label.clone();
                let tooltip = tab.tooltip.clone();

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
                let mut item = div()
                    .h_full()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(tab_pill);
                if idx + 1 < tab_count {
                    let show_sep = !active && !hovered && !next_active_or_hovered;
                    item = item.child(div().w(px(1.0)).h(px(14.0)).flex_shrink_0().bg(
                        if show_sep {
                            Palette::hsla_alpha(pal.edge(), 0.35)
                        } else {
                            transparent_black()
                        },
                    ));
                }
                strip = strip.child(item);
            }

            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .child(
                    strip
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
                        })),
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
            let active_title =
                active_tab_ref.map_or_else(|| "MarkType".into(), |t| t.title.clone());
            let active_path_disp = active_tab_ref
                .and_then(|t| t.path.as_deref())
                .map(display_path)
                .unwrap_or_else(|| active_title.clone());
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
                                    wb.tab_menu_scroll.scroll_to_item(wb.active_tab);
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

        let sidebar_el = if self.sidebar_open {
            let ent_menu = cx.entity();
            let ent_sb = cx.entity();
            let ent_ws_sb = cx.entity();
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
                    width: sidebar_w,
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
                    workspace_shortcut_hint: self.format_shortcut_hint("switch_workspace"),
                    recent_workspace_count: self.prefs.recent_workspaces.len(),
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
                            wb.sidebar_resizing = None;
                            wb.sidebar_resize_hover = false;
                            cx.notify();
                        });
                    }),
                    on_switch_workspace: Rc::new(move |w, cx| {
                        ent_ws_sb.update(cx, |wb, cx| {
                            wb.open_workspace_switcher(w, cx);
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
        let toc_on_right = self.prefs.toc_position == TocPosition::Right;
        let toc_w = clamp_toc_width(self.prefs.toc_width, canvas_w);
        let next_toc_pos = if toc_on_right {
            TocPosition::Left
        } else {
            TocPosition::Right
        };
        let side_switch_icon = if toc_on_right {
            "sidebar"
        } else {
            "panel-right"
        };
        let side_switch_tip = tr(
            lang,
            if toc_on_right {
                "toc.move_left"
            } else {
                "toc.move_right"
            },
        );
        let mut toc_inline_panel = if wide_toc_open {
            let collapse_btn = IconButton::new(
                "toc-collapse",
                if toc_on_right {
                    "chevrons-right"
                } else {
                    "chevrons-left"
                },
                format!(
                    "{} ({})",
                    tr(lang, "toc.collapse"),
                    format_shortcut_display("ctrl-shift-l")
                ),
                pal,
            )
            .compact()
            .quiet()
            .on_click(cx.listener(move |wb, _, _, cx| {
                wb.toggle_toc(wide_canvas, cx);
            }));
            let switch_btn = IconButton::new(
                "toc-switch-side",
                side_switch_icon,
                side_switch_tip.clone(),
                pal,
            )
            .compact()
            .quiet()
            .on_click(cx.listener(move |wb, _, _, cx| {
                wb.set_toc_position(next_toc_pos, cx);
            }));
            let header = div()
                .pt(px(10.0))
                .px(px(12.0))
                .pb(px(4.0))
                .flex()
                .items_center()
                .justify_between();
            let header = if toc_on_right {
                header.child(switch_btn).child(collapse_btn)
            } else {
                header.child(collapse_btn).child(switch_btn)
            };
            Some(
                div()
                    .id("toc-inline")
                    .w(px(toc_w))
                    .flex_shrink_0()
                    .h_full()
                    .bg(rgb(pal.paper))
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(self.render_toc_tree(&toc_headings, active_heading, pal, false, cx)),
            )
        } else {
            None
        };
        let mut toc_resize_handle = if wide_toc_open {
            let active_resize = self.toc_resizing.is_some();
            let line_w = if active_resize || self.toc_resize_hover {
                2.0
            } else {
                1.0
            };
            let line_color = if active_resize {
                Palette::hsla(pal.accent)
            } else if self.toc_resize_hover {
                Palette::hsla_alpha(pal.accent, 0.72)
            } else {
                Palette::hsla_alpha(pal.border, 0.45)
            };
            Some(
                div()
                    .id("toc-resize-handle")
                    .w(px(6.0))
                    .flex_shrink_0()
                    .h_full()
                    .cursor_col_resize()
                    .bg(rgb(pal.paper))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                        if wb.toc_resize_hover != *hovered {
                            wb.toc_resize_hover = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if ev.click_count >= 2 {
                                wb.prefs.toc_width = DEFAULT_TOC_WIDTH;
                                wb.toc_resizing = None;
                                wb.persist_prefs();
                                cx.notify();
                            } else {
                                wb.toc_resizing = Some(TocResizeDrag {
                                    start_x: f32::from(ev.position.x),
                                    start_width: toc_w,
                                    on_right: toc_on_right,
                                });
                                cx.notify();
                            }
                        }),
                    )
                    .child(div().w(px(line_w)).h_full().bg(line_color)),
            )
        } else {
            None
        };
        if !toc_on_right
            && let Some(toc_panel) = toc_inline_panel.take()
            && let Some(handle) = toc_resize_handle.take()
        {
            center_row = center_row.child(toc_panel).child(handle);
        }

        let mut editor_pane = div().relative().flex_1().min_w_0().h_full();
        if let Some(writer) = active_writer {
            editor_pane = editor_pane.child(writer);
        }
        if has_headings && !wide_toc_open {
            if self.toc_narrow_open {
                editor_pane = editor_pane.child(
                    div()
                        .id("toc-peek-backdrop")
                        .occlude()
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|wb, _, _, cx| {
                                wb.toc_narrow_open = false;
                                wb.toc_hover = false;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|wb, _, _, cx| {
                                wb.toc_narrow_open = false;
                                wb.toc_hover = false;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
            }
            let show_card = self.toc_hover || self.toc_narrow_open;
            let fp = pal.floating();
            let card_max_h = (vp_h - 140.0).clamp(180.0, 480.0);
            editor_pane = editor_pane.child(
                div()
                    .id("toc-float-zone")
                    .absolute()
                    .top(px(10.0))
                    .when(toc_on_right, |d| d.right(px(16.0)).items_end())
                    .when(!toc_on_right, |d| d.left(px(12.0)).items_start())
                    .flex()
                    .flex_col()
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
                        let peek_w = toc_w.max(264.0).min((canvas_w - 32.0).max(240.0));
                        d.child(
                            div()
                                .id("toc-peek-card")
                                .w(px(peek_w))
                                .max_h(px(card_max_h))
                                .rounded(px(12.0))
                                .bg(rgb(fp.paper))
                                .border_1()
                                .border_color(Palette::hsla_alpha(fp.border, 0.9))
                                .shadow_lg()
                                .flex()
                                .flex_col()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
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
                                        )
                                        .child(
                                            IconButton::new(
                                                "toc-peek-switch-side",
                                                side_switch_icon,
                                                side_switch_tip.clone(),
                                                fp,
                                            )
                                            .compact()
                                            .quiet()
                                            .on_click(
                                                cx.listener(move |wb, _, _, cx| {
                                                    wb.set_toc_position(next_toc_pos, cx);
                                                }),
                                            ),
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
            let ent_toggle = ent.clone();
            let ent_w = ent.clone();
            let ent_r = ent.clone();
            let ent_s = ent.clone();
            let ent_p = ent.clone();
            let ent_n = ent.clone();
            let ent_r1 = ent.clone();
            let ent_ra = ent.clone();
            let ent_cl = ent.clone();
            // Reserve real layout space so first-line matches stay visible at any width.
            let find_row = div()
                .flex()
                .flex_shrink_0()
                .justify_end()
                .px(px(8.0))
                .py(px(6.0))
                .child(render_find_bar(
                    &self.find,
                    lang,
                    pal,
                    read_only,
                    &self.find_query_input,
                    &self.find_replace_input,
                    Rc::new(move |w, cx| {
                        ent_toggle.update(cx, |wb, cx| {
                            wb.find.show_replace = !wb.find.show_replace;
                            Self::focus_input(&wb.find_query_input, w, cx);
                            cx.notify();
                        });
                    }),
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
                ));
            editor_pane = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(find_row)
                .child(editor_pane.min_h_0());
        }

        center_row = center_row.child(editor_pane);
        if let Some(handle) = toc_resize_handle {
            center_row = center_row.child(handle);
        }
        if let Some(toc_panel) = toc_inline_panel {
            center_row = center_row.child(toc_panel);
        }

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
        let retry_backup = active_dirty
            && !active_tab_ref.is_some_and(|t| t.conflict)
            && self.recovery.as_ref().is_some_and(|r| r.failed);
        let status_notice: Option<(String, u32)> = if active_tab_ref.is_some_and(|t| t.conflict) {
            Some((tr(lang, "status.conflict"), pal.danger))
        } else if retry_backup {
            Some((tr(lang, "status.backup_failed"), pal.danger))
        } else if read_only {
            Some((tr(lang, "status.readonly"), pal.muted))
        } else if active_dirty {
            let lbl = if active_tab_ref.is_some_and(|t| {
                self.recovery.as_ref().is_some_and(|r| {
                    r.backed_up(t.id, t.writer.read(cx).editor.document.revision())
                })
            }) {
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
        let update_pill: Option<(String, u32, IconName)> = match &self.update_state {
            UpdateState::Available(r) => Some((
                tr_name(lang, "update.status_pill_available", &r.version.to_string()),
                pal.accent,
                IconName::ArrowDown,
            )),
            UpdateState::Downloading { progress, .. } => {
                let (dl, tot) = progress.snapshot();
                let pct = if tot > 0 {
                    format!(
                        "{}%",
                        ((dl as f32 / tot as f32).clamp(0.0, 1.0) * 100.0).round() as u32
                    )
                } else {
                    format_bytes(dl)
                };
                Some((
                    tr_name(lang, "update.status_pill_downloading", &pct),
                    pal.accent,
                    IconName::ArrowDown,
                ))
            }
            UpdateState::ReadyToInstall(s) => Some((
                tr_name(
                    lang,
                    "update.status_pill_ready",
                    &s.release.version.to_string(),
                ),
                pal.success,
                IconName::CircleCheck,
            )),
            _ => None,
        };
        if let Some((pill_lbl, pill_color, pill_icon)) = update_pill {
            footer_right = footer_right.child(
                Button::new("ft-update-pill")
                    .ghost()
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded(px(999.0))
                    .cursor_pointer()
                    .bg(Palette::hsla_alpha(pill_color, 0.14))
                    .text_color(Palette::hsla(pill_color))
                    .tooltip(tr(lang, "update.dialog_title"))
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.overlay = OverlayKind::UpdateDialog;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(ft_sz - 0.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(ui_icon(pill_icon, 12.0, pill_color))
                            .child(pill_lbl),
                    ),
            );
        }
        if let Some((lbl, dot)) = status_notice {
            footer_right = footer_right.child(
                div()
                    .id("backup-status")
                    .when(retry_backup, |d| {
                        d.cursor_pointer().on_click(cx.listener(|wb, _, _, cx| {
                            wb.enqueue_checkpoint(cx);
                        }))
                    })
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
        if let Some((line, col)) = line_col {
            footer_right = footer_right.child(
                div()
                    .text_size(px(ft_sz))
                    .text_color(Palette::hsla(pal.muted))
                    .child(format!("Ln {line}, Col {col}")),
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
        let is_palette = matches!(
            self.overlay,
            OverlayKind::CommandPalette | OverlayKind::WorkspaceSwitcher
        );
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
        if entered_non_palette_modal && self.overlay != OverlayKind::LinkDialog {
            window.focus(&self.wb_focus, cx);
        }
        self.modal_was_palette = is_palette;
        self.modal_was_settings = is_settings;

        let sidebar_resize_handle = if self.sidebar_open {
            let active_resize = self.sidebar_resizing.is_some();
            let line_w = if active_resize || self.sidebar_resize_hover {
                2.0
            } else {
                1.0
            };
            let line_color = if active_resize {
                Palette::hsla(pal.accent)
            } else if self.sidebar_resize_hover {
                Palette::hsla_alpha(pal.accent, 0.72)
            } else {
                Palette::hsla_alpha(pal.edge(), 0.65)
            };
            Some(
                div()
                    .id("sidebar-resize-handle")
                    .w(px(6.0))
                    .flex_shrink_0()
                    .h_full()
                    .cursor_col_resize()
                    .bg(rgb(pal.paper))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                        if wb.sidebar_resize_hover != *hovered {
                            wb.sidebar_resize_hover = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if ev.click_count >= 2 {
                                wb.prefs.sidebar_width = DEFAULT_SIDEBAR_WIDTH;
                                wb.sidebar_resizing = None;
                                wb.persist_prefs();
                                cx.notify();
                            } else {
                                wb.sidebar_resizing = Some(SidebarResizeDrag {
                                    start_x: f32::from(ev.position.x),
                                    start_width: sidebar_w,
                                });
                                cx.notify();
                            }
                        }),
                    )
                    .child(div().w(px(line_w)).h_full().bg(line_color)),
            )
        } else {
            None
        };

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
            .on_action(cx.listener(|wb, _: &super::SwitchWorkspace, window, cx| {
                wb.open_workspace_switcher(window, cx);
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
                wb.sidebar_resizing = None;
                wb.sidebar_resize_hover = false;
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
                if wb.sidebar_resizing.is_some() {
                    wb.finish_sidebar_resize(cx);
                } else if wb.toc_resizing.is_some() {
                    wb.finish_toc_resize(cx);
                } else if step_escape_overlay(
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
            .flex()
            .flex_row()
            .when_some(sidebar_el, |d, sb| d.child(sb))
            .when_some(sidebar_resize_handle, |d, handle| d.child(handle))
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

        if self.sidebar_resizing.is_some() {
            root = root.child(
                div()
                    .id("sidebar-resize-capture")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .cursor_col_resize()
                    .on_mouse_move(cx.listener(move |wb, ev: &MouseMoveEvent, _, cx| {
                        let Some(drag) = wb.sidebar_resizing else {
                            return;
                        };
                        if !wb.sidebar_open || ev.pressed_button != Some(MouseButton::Left) {
                            wb.finish_sidebar_resize(cx);
                            return;
                        }
                        let delta = f32::from(ev.position.x) - drag.start_x;
                        let next_w = clamp_sidebar_width(drag.start_width + delta, vp_w);
                        if (wb.prefs.sidebar_width - next_w).abs() >= 0.5 {
                            wb.prefs.sidebar_width = next_w;
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|wb, _, _, cx| wb.finish_sidebar_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|wb, _, _, cx| wb.finish_sidebar_resize(cx)),
                    ),
            );
        }

        if self.toc_resizing.is_some() {
            root = root.child(
                div()
                    .id("toc-resize-capture")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .cursor_col_resize()
                    .on_mouse_move(cx.listener(move |wb, ev: &MouseMoveEvent, _, cx| {
                        let Some(drag) = wb.toc_resizing else {
                            return;
                        };
                        if !wide_toc_open || ev.pressed_button != Some(MouseButton::Left) {
                            wb.finish_toc_resize(cx);
                            return;
                        }
                        let cur_x = f32::from(ev.position.x);
                        let delta = if drag.on_right {
                            drag.start_x - cur_x
                        } else {
                            cur_x - drag.start_x
                        };
                        let next_w = clamp_toc_width(drag.start_width + delta, canvas_w);
                        if (wb.prefs.toc_width - next_w).abs() >= 0.5 {
                            wb.prefs.toc_width = next_w;
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|wb, _, _, cx| wb.finish_toc_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|wb, _, _, cx| wb.finish_toc_resize(cx)),
                    ),
            );
        }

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
                let rows = match (read_only, has_sel) {
                    (true, false) => 1,
                    (true, true) => 2,
                    (false, false) => 4,
                    (false, true) => 6,
                };
                let height = 28.0 + rows as f32 * 40.0;
                let left = menu_origin(pos.x.into(), vp_w, 230.0);
                let top = menu_origin(pos.y.into(), vp_h, height);
                let mut menu = UiMenu::new("editor-context-menu", pal).max_height(vp_h - top - 8.0);
                if has_sel && !read_only {
                    let ent_c = ent.clone();
                    menu = menu.item(
                        UiMenuRow::new("ctx-cut", if english { "Cut" } else { "剪切" }, pal)
                            .shortcut("Ctrl+X")
                            .on_click(move |w, cx| {
                                ent_c.update(cx, |wb, cx| {
                                    wb.overlay = OverlayKind::None;
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer.update(cx, |v, cx| v.cut_current_selection(w, cx));
                                    }
                                    cx.notify();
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
                                    cx.notify();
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
                                    cx.notify();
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
                                cx.notify();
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
                                    cx.notify();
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
                                    cx.notify();
                                });
                            }),
                        );
                }
                root.child(
                    self.wrap_popup_menu(
                        div().absolute().top(px(top)).left(px(left)).child(menu),
                        cx,
                    ),
                )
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
                let positioned = div().absolute().top(px(42.0)).left(px(8.0)).child(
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
                                            cx.notify();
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
                                            cx.notify();
                                            wb.prompt_open_folder(w, cx);
                                        });
                                    }
                                }),
                        )
                        .item(
                            UiMenuRow::new("fm-switch-ws", tr(lang, "menu.switch_workspace"), pal)
                                .shortcut(self.format_shortcut_hint("switch_workspace"))
                                .icon_spacer()
                                .on_click({
                                    let ent = cx.entity();
                                    move |w, cx| {
                                        ent.update(cx, |wb, cx| {
                                            wb.open_workspace_switcher(w, cx);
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
                                .shortcut(self.format_shortcut_hint("open_replace"))
                                .icon(IconName::Search)
                                .on_click({
                                    let ent = cx.entity();
                                    move |w, cx| {
                                        ent.update(cx, |wb, cx| {
                                            wb.overlay = OverlayKind::None;
                                            wb.open_find(true, w, cx);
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
                            UiMenuRow::new(
                                "fm-updates",
                                match &self.update_state {
                                    UpdateState::Available(r) => tr_name(
                                        lang,
                                        "update.menu_available",
                                        &r.version.to_string(),
                                    ),
                                    UpdateState::ReadyToInstall(s) => tr_name(
                                        lang,
                                        "update.menu_ready",
                                        &s.release.version.to_string(),
                                    ),
                                    _ => tr(lang, "menu.check_updates"),
                                },
                                pal,
                            )
                            .icon(match &self.update_state {
                                UpdateState::Available(_)
                                | UpdateState::Downloading { .. }
                                | UpdateState::ReadyToInstall(_) => IconName::ArrowDown,
                                _ => IconName::Info,
                            })
                            .on_click({
                                let ent = cx.entity();
                                move |_, cx| {
                                    ent.update(cx, |wb, cx| {
                                        wb.start_update_check(true, false, cx);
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
                                        ent.update(cx, |wb, cx| {
                                            wb.overlay = OverlayKind::None;
                                            wb.request_quit(cx);
                                        });
                                    }
                                }),
                        ),
                );
                root.child(self.wrap_popup_menu(positioned, cx))
            }
            OverlayKind::TabListMenu => {
                let mut menu = UiMenu::new("tab-list-menu", pal)
                    .width(260.0)
                    .track_scroll(&self.tab_menu_scroll)
                    .max_height((vp_h - 56.0).max(80.0));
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
                root.child(self.wrap_popup_menu(
                    div().absolute().top(px(42.0)).right(px(12.0)).child(menu),
                    cx,
                ))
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
                                        cx.notify();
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
                                                cx.reveal_path(&system_open_path(&p));
                                            }
                                            cx.notify();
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
                                            cx.notify();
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

                root.child(
                    self.wrap_popup_menu(
                        div().absolute().top(px(top)).left(px(left)).child(menu),
                        cx,
                    ),
                )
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
            OverlayKind::WorkspaceSwitcher => {
                let rows = self.build_workspace_switcher_rows(cx);
                let sel_idx = self.ws_switcher_selected.min(rows.len().saturating_sub(1));

                let list_area = if rows.is_empty() {
                    let empty_key = if self.prefs.recent_workspaces.is_empty() {
                        "workspace.empty"
                    } else {
                        "workspace.no_match"
                    };
                    div()
                        .w_full()
                        .py(px(28.0))
                        .px(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.0))
                        .text_color(Palette::hsla(pal.muted))
                        .child(tr(lang, empty_key))
                        .into_any_element()
                } else {
                    let mut list = div()
                        .id("ws-switcher-list")
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .max_h(px(300.0))
                        .overflow_y_scroll()
                        .track_scroll(&self.ws_switcher_scroll);

                    for (idx, (ws, is_current, tab_count)) in rows.into_iter().enumerate() {
                        let selected = idx == sel_idx;
                        let name = Self::workspace_display_name(&ws.path);
                        let full_path = display_path(&ws.path);
                        let tabs_badge = match tab_count {
                            0 => None,
                            1 => Some(tr(lang, "workspace.one_tab")),
                            n => Some(tr_count(lang, "workspace.tabs_count", n)),
                        };

                        let pick_path = ws.path.clone();
                        let ent_pick = cx.entity();
                        let rm_path = ws.path;
                        let ent_rm = cx.entity();

                        let mut title_row = div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::hsla(pal.ink))
                                    .child(name),
                            );
                        if is_current {
                            title_row = title_row.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(Palette::hsla_alpha(pal.accent, 0.14))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(Palette::hsla(pal.accent))
                                    .child(tr(lang, "workspace.current_badge")),
                            );
                        }
                        if let Some(tab_lbl) = tabs_badge {
                            title_row = title_row.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(Palette::hsla_alpha(
                                        pal.ink,
                                        if pal.dark { 0.08 } else { 0.05 },
                                    ))
                                    .text_size(px(11.0))
                                    .text_color(Palette::hsla(pal.muted))
                                    .child(tab_lbl),
                            );
                        }

                        let row = div()
                            .id(("ws-row", idx))
                            .w_full()
                            .rounded(px(7.0))
                            .when(selected, |d| d.bg(Palette::hsla(pal.accent_soft)))
                            .hover(move |s| {
                                s.bg(Palette::hsla(if selected {
                                    pal.accent_soft
                                } else {
                                    pal.hover
                                }))
                            })
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .pr(px(6.0))
                            .child(
                                div()
                                    .id(("ws-pick", idx))
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .cursor_pointer()
                                    .on_click(move |_, w, cx| {
                                        let dir = pick_path.clone();
                                        ent_pick.update(cx, |wb, cx| {
                                            wb.switch_to_workspace(dir, w, cx);
                                        });
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(9.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(Palette::hsla(if is_current {
                                                pal.accent
                                            } else {
                                                pal.muted
                                            }))
                                            .child(icon("folder").with_size(px(15.0))),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.5))
                                            .child(title_row)
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(Palette::hsla(pal.muted))
                                                    .child(full_path),
                                            ),
                                    ),
                            )
                            .when(!is_current, |d| {
                                d.child(
                                    IconButton::new(
                                        ("ws-rm", idx),
                                        "close",
                                        tr(lang, "workspace.remove_tooltip"),
                                        pal,
                                    )
                                    .compact()
                                    .quiet()
                                    .on_click(
                                        move |_, _, cx| {
                                            let dir = rm_path.clone();
                                            ent_rm.update(cx, |wb, cx| {
                                                if wb.prefs.remove_workspace(&dir) && !wb.preview {
                                                    wb.persist_prefs();
                                                }
                                                let remaining =
                                                    wb.build_workspace_switcher_rows(cx).len();
                                                wb.ws_switcher_selected = wb
                                                    .ws_switcher_selected
                                                    .min(remaining.saturating_sub(1));
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                            });
                        list = list.child(row);
                    }

                    div()
                        .relative()
                        .w_full()
                        .child(list)
                        .vertical_scrollbar(&self.ws_switcher_scroll)
                        .into_any_element()
                };

                let ent_d = cx.entity();
                let ent_open = cx.entity();
                let open_folder_hint = self.format_shortcut_hint("open_folder");
                let open_other_label = if open_folder_hint.is_empty() {
                    tr(lang, "workspace.open_other")
                } else {
                    format!(
                        "{} ({})",
                        tr(lang, "workspace.open_other"),
                        open_folder_hint
                    )
                };

                let mut dlg = UiDialog::new("ws-switcher-dlg", tr(lang, "workspace.title"), pal)
                    .width(560.0)
                    .on_dismiss(move |_, cx| {
                        ent_d.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
                            cx.notify();
                        });
                    })
                    .child(UiTextField::new(&self.ws_switcher_input))
                    .child(list_area);

                if self.folder_root.is_some() {
                    let ent_close = cx.entity();
                    dlg = dlg.footer_action(
                        UiButton::new("ws-close-cur", tr(lang, "workspace.close_current"), pal)
                            .on_click(move |_, w, cx| {
                                ent_close.update(cx, |wb, cx| {
                                    wb.close_current_workspace(w, cx);
                                });
                            }),
                    );
                }

                dlg = dlg.footer_action(
                    UiButton::new("ws-open-other", open_other_label, pal)
                        .tone(ButtonTone::Primary)
                        .on_click(move |_, w, cx| {
                            ent_open.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                wb.prompt_open_folder(w, cx);
                                cx.notify();
                            });
                        }),
                );

                root.child(dlg)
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
                let ent10 = cx.entity();
                let ent11 = cx.entity();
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
                        update_state: &self.update_state,
                        install_kind: self.install_kind,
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
                                let prev_workspaces = wb.prefs.recent_workspaces.clone();
                                wb.prefs = Preferences::default();
                                wb.prefs.recent_workspaces = prev_workspaces;
                                crate::i18n::set_language(wb.prefs.language);
                                if wb.prefs.language != prev_lang {
                                    wb.rebuild_localized_inputs(w, cx);
                                }
                                let assets_dir = wb.prefs.assets_subdir.clone();
                                wb.set_assets_input
                                    .update(cx, |i, cx| i.set_value(assets_dir, w, cx));
                                super::apply_custom_shortcuts(&wb.prefs.shortcuts, cx);
                                wb.apply_prefs_to_tabs(cx);
                                wb.toc_pinned = wb.prefs.toc_auto_open;
                                wb.toc_resizing = None;
                                wb.toc_resize_hover = false;
                                wb.sidebar_resizing = None;
                                wb.sidebar_resize_hover = false;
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
                                let target = system_open_path(&dir);
                                if target.exists() {
                                    cx.open_with_system(&target);
                                } else {
                                    let msg = if wb.prefs.language.is_english() {
                                        format!("Folder not found: {}", display_path(&target))
                                    } else {
                                        format!("未找到目录：{}", display_path(&target))
                                    };
                                    wb.show_toast(FeedbackTone::Warning, msg, cx);
                                }
                            });
                        }),
                        on_check_updates: Rc::new(move |_, cx| {
                            ent10.update(cx, |wb, cx| {
                                wb.start_update_check(true, true, cx);
                            });
                        }),
                        on_open_update_dialog: Rc::new(move |_, cx| {
                            ent11.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::UpdateDialog;
                                cx.notify();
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
                        ent_open.update(cx, |wb, cx| {
                            let target = system_open_path(&path);
                            if target.exists() {
                                cx.open_with_system(&target);
                            } else {
                                let msg = if wb.prefs.language.is_english() {
                                    format!("Output file not found: {}", display_path(&target))
                                } else {
                                    format!("未找到导出文件：{}", display_path(&target))
                                };
                                wb.show_toast(FeedbackTone::Warning, msg, cx);
                            }
                        });
                    }),
                    Rc::new(move |path, _, cx| {
                        ent_rev.update(cx, |_, cx| cx.reveal_path(&system_open_path(&path)));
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
            OverlayKind::CloseConfirm { tab_id } => {
                let name = self
                    .tabs
                    .iter()
                    .find(|t| t.id == tab_id)
                    .map_or_else(|| "Document".into(), |t| t.document_identity(cx));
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
                                    wb.overlay = OverlayKind::None;
                                    if let Some(idx) = wb.tab_index(tab_id) {
                                        wb.force_close_tab(idx, window, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .footer_action(
                            UiButton::new("cc-save", tr(lang, "dialogs.save"), pal)
                                .tone(ButtonTone::Primary)
                                .on_click(cx.listener(move |wb, _, window, cx| {
                                    wb.overlay = OverlayKind::None;
                                    wb.save_and_close(tab_id, window, cx);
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
                                .child(if count == 0 {
                                    tr(lang, "dialogs.session_only_failed")
                                } else {
                                    tr_count(
                                        lang,
                                        if self.recovery.is_some() {
                                            "dialogs.exit_message"
                                        } else {
                                            "dialogs.no_recovery"
                                        },
                                        count,
                                    )
                                }),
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
                            UiButton::new(
                                "ex-discard",
                                tr(
                                    lang,
                                    if count == 0 {
                                        "dialogs.exit_without_session"
                                    } else {
                                        "dialogs.discard"
                                    },
                                ),
                                pal,
                            )
                            .tone(ButtonTone::Danger)
                            .on_click(cx.listener(
                                move |wb, _, _, cx| {
                                    if count == 0 && wb.tabs.iter().any(|tab| tab.is_dirty(cx)) {
                                        wb.request_quit(cx);
                                        return;
                                    }
                                    if count > 0 {
                                        wb.discard_and_quit(cx);
                                    } else {
                                        wb.force_quit_confirmed = true;
                                        cx.quit();
                                    }
                                },
                            )),
                        )
                        .when(self.recovery.is_some() && count > 0, |dlg| {
                            dlg.footer_action(
                                UiButton::new("ex-keep", tr(lang, "dialogs.keep_drafts"), pal)
                                    .tone(ButtonTone::Secondary)
                                    .on_click(cx.listener(|wb, _, _, cx| {
                                        wb.quit_with_session(cx);
                                    })),
                            )
                        })
                        .footer_action(
                            UiButton::new(
                                "ex-save-all",
                                tr(
                                    lang,
                                    if count == 0 {
                                        "dialogs.retry"
                                    } else {
                                        "dialogs.save_all_exit"
                                    },
                                ),
                                pal,
                            )
                            .tone(ButtonTone::Primary)
                            .on_click(cx.listener(
                                |wb, _, window, cx| {
                                    wb.save_dirty_tabs(AfterSave::Exit, window, cx);
                                },
                            )),
                        ),
                )
            }
            OverlayKind::ConflictDialog { tab_id, pending } => {
                let ent_d = cx.entity();
                let path = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == tab_id)
                    .map(|tab| tab.document_identity(cx))
                    .unwrap_or_default();
                let after_reload = pending.clone();
                root.child(
                    UiDialog::new("conflict-dlg", tr(lang, "dialogs.conflict_title"), pal)
                        .width(540.0)
                        .on_dismiss(move |_, cx| {
                            ent_d.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .w_full()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(Palette::hsla(pal.ink))
                                .child(path),
                        )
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
                                .on_click(cx.listener(move |wb, _, window, cx| {
                                    if let Some(idx) = wb.tab_index(tab_id)
                                        && wb.reload_tab_from_disk(idx, cx)
                                    {
                                        wb.process_saves(after_reload.clone(), window, cx);
                                    }
                                })),
                        )
                        .footer_action(
                            UiButton::new("cf-save-copy", tr(lang, "menu.save_as"), pal)
                                .tone(ButtonTone::Primary)
                                .on_click(cx.listener(move |wb, _, window, cx| {
                                    wb.overlay = OverlayKind::None;
                                    wb.prompt_save_as(tab_id, pending.clone(), window, cx);
                                })),
                        ),
                )
            }
            OverlayKind::UpdateDialog => root.child(self.render_update_dialog(pal, vp_h, cx)),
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
    fn dirty_comparison_follows_edits_undo_and_new_saved_baselines() {
        let mut doc = crate::mv_core::document::Document::new("one");
        let mut saved = super::SavedText::new("one".into());
        assert!(!saved.differs_from(&doc));
        doc.replace(0..3, "two").unwrap();
        assert!(saved.differs_from(&doc));
        assert!(saved.differs_from(&doc));
        assert!(doc.undo());
        assert!(!saved.differs_from(&doc));
        assert!(doc.redo());
        assert!(saved.differs_from(&doc));
        saved = super::SavedText::new("two".into());
        assert!(!saved.differs_from(&doc));
        assert!(doc.undo());
        assert!(saved.differs_from(&doc));
    }

    #[test]
    fn selected_or_next_match_handles_adjacent_reverse_and_wraparound() {
        let matches = [1..4, 4..7, 10..13];
        for (selection, head, expected) in [
            (1..4, 4, 0),
            (4..7, 4, 1),
            (4..4, 4, 1),
            (5..5, 5, 2),
            (11..11, 11, 0),
            (10..13, 13, 2),
        ] {
            assert_eq!(
                super::selected_or_next_match(&matches, selection, head),
                Some(expected)
            );
        }
        assert_eq!(super::selected_or_next_match(&[], 0..0, 0), None);
    }

    #[test]
    fn refreshing_a_visual_search_keeps_the_selected_result() {
        let mut prose = ProseEngine::from_markdown("foo foo");
        let found = prose
            .find_visual_matches(&Default::default(), false, "foo")
            .unwrap();
        let revision = prose.revision();
        assert!(prose.set_text_selection(found[1].start, found[1].end));
        assert_eq!(prose.revision(), revision);
        let sel = prose.selection();
        let index =
            super::selected_or_next_match(&found, sel.from()..sel.to(), sel.head()).unwrap();
        assert_eq!(index, 1);
        assert!(prose.replace_visual_matches(std::slice::from_ref(&found[index]), "X"));
        assert_eq!(prose.to_markdown().trim(), "foo X");
    }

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
            OverlayKind::WorkspaceSwitcher,
            OverlayKind::FileMenu,
            OverlayKind::UpdateDialog,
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
    fn local_paths_decode_after_splitting_the_heading_and_query() {
        let (path, fragment) = super::local_link_target("my%20docs/a%23b.md?view=1#%E7%AB%A0");
        assert_eq!(path, Path::new("my docs/a#b.md"));
        assert_eq!(fragment, Some("%E7%AB%A0"));
        assert_eq!(super::local_link_target("a+b.md#"), ("a+b.md".into(), None));
    }

    #[test]
    fn menus_fit_near_either_edge_of_the_minimum_window() {
        for (viewport, size) in [(760.0, 230.0), (520.0, 388.0)] {
            for anchor in [0.0, 20.0, 104.0, viewport - 1.0] {
                let origin = super::menu_origin(anchor, viewport, size);
                assert!(origin >= 8.0 && origin + size <= viewport - 8.0);
            }
        }
    }

    #[test]
    fn titles_distinguish_drafts_and_files_in_identically_named_folders() {
        assert_eq!(
            super::draft_title("草稿", ["草稿 1", "草稿 3", "欢迎"]),
            "草稿 2"
        );
        let names = compute_tab_display_labels(&[
            ("a.md".into(), Some(Path::new("a/docs/a.md"))),
            ("a.md".into(), Some(Path::new("b/docs/a.md"))),
        ]);
        assert_ne!(names[0], names[1]);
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
    fn clamp_sidebar_width_protects_workspace_and_bounds() {
        use crate::preferences::{DEFAULT_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH};

        assert!(
            (super::clamp_sidebar_width(DEFAULT_SIDEBAR_WIDTH, 1220.0) - DEFAULT_SIDEBAR_WIDTH)
                .abs()
                < 0.01
        );
        assert!((super::clamp_sidebar_width(80.0, 1220.0) - MIN_SIDEBAR_WIDTH).abs() < 0.01);
        assert!((super::clamp_sidebar_width(900.0, 1220.0) - MAX_SIDEBAR_WIDTH).abs() < 0.01);
        assert!((super::clamp_sidebar_width(350.0, 740.0) - 220.0).abs() < 0.01);
        assert!(
            (super::clamp_sidebar_width(f32::NAN, 1220.0) - DEFAULT_SIDEBAR_WIDTH).abs() < 0.01
        );
    }

    #[test]
    fn clamp_toc_width_protects_editor_and_bounds() {
        use crate::preferences::{DEFAULT_TOC_WIDTH, MAX_TOC_WIDTH, MIN_TOC_WIDTH};

        assert!(
            (super::clamp_toc_width(DEFAULT_TOC_WIDTH, 1220.0) - DEFAULT_TOC_WIDTH).abs() < 0.01
        );
        assert!((super::clamp_toc_width(80.0, 1220.0) - MIN_TOC_WIDTH).abs() < 0.01);
        assert!((super::clamp_toc_width(900.0, 1220.0) - MAX_TOC_WIDTH).abs() < 0.01);
        // Tight wide canvas (1040 - 480 = 560 -> capped at MAX_TOC_WIDTH; 700 - 480 = 220)
        assert!((super::clamp_toc_width(350.0, 700.0) - 220.0).abs() < 0.01);
        assert!((super::clamp_toc_width(f32::NAN, 1220.0) - DEFAULT_TOC_WIDTH).abs() < 0.01);
    }

    #[test]
    fn system_open_path_preserves_unicode_and_strips_verbatim_prefix() {
        let plain = Path::new(r"D:\work\project\客户反馈\需求说明书.pdf");
        assert_eq!(super::system_open_path(plain), plain);

        #[cfg(windows)]
        {
            let verbatim = Path::new(r"\\?\D:\work\project\客户反馈\需求说明书.pdf");
            assert_eq!(super::system_open_path(verbatim), plain);

            let unc = Path::new(r"\\?\UNC\server\share\文档.pdf");
            assert_eq!(
                super::system_open_path(unc),
                Path::new(r"\\server\share\文档.pdf")
            );
        }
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
