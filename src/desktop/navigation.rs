//! Full-height collapsible left sidebar: Open Documents, Local Folder tree, and Recent files.

use crate::desktop::assets::icon;
use crate::desktop::controls::IconButton;
use crate::desktop::theme::{Palette, mix_rgb};
use crate::desktop::ui::{PathCb, UiCb, UiTextField, UsizeCb, ui_icon};
use crate::i18n::{UiLanguage, tr};
use crate::preferences::same_workspace_path;
use crate::storage::{FolderEntry, display_path};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::InputState;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Entity, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled, WindowControlArea, div, px, rgb,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub(crate) struct OpenTabSummary {
    pub id: usize,
    pub label: String,
    pub tooltip: String,
    pub active: bool,
    pub dirty: bool,
    pub read_only: bool,
}

pub(crate) struct SidebarProps<'a> {
    pub lang: UiLanguage,
    pub palette: Palette,
    pub ui_font_size: f32,
    pub width: f32,
    pub open_tabs: &'a [OpenTabSummary],
    pub recent_paths: &'a [PathBuf],
    pub folder_root: Option<&'a Path>,
    pub entries: &'a [FolderEntry],
    pub scanning: bool,
    pub visible_limit: usize,
    pub collapsed_folders: &'a HashSet<PathBuf>,
    pub active_file: Option<&'a Path>,
    pub filter_input: &'a Entity<InputState>,
    pub filter_text: &'a str,
    pub scroll_handle: &'a ScrollHandle,
    pub open_docs_expanded: bool,
    pub folder_expanded: bool,
    pub recent_expanded: bool,
    pub menu_open: bool,
    pub menu_shortcut_hint: String,
    pub sidebar_shortcut_hint: String,
    pub workspace_shortcut_hint: String,
    pub recent_workspace_count: usize,
}

pub(crate) struct SidebarCallbacks {
    pub on_toggle_menu: UiCb,
    pub on_toggle_sidebar: UiCb,
    pub on_switch_workspace: UiCb,
    pub on_toggle_open_docs: UiCb,
    pub on_toggle_folder: UiCb,
    pub on_toggle_recent: UiCb,
    pub on_new_doc: UiCb,
    pub on_switch_doc_tab: UsizeCb,
    pub on_close_doc_tab: UsizeCb,
    pub on_open_folder: UiCb,
    pub on_refresh_folder: UiCb,
    pub on_more_files: UiCb,
    pub on_new_file: UiCb,
    pub on_open_entry: PathCb,
    pub on_toggle_subdir: PathCb,
}

pub(crate) fn render_sidebar(
    props: SidebarProps<'_>,
    callbacks: SidebarCallbacks,
) -> impl IntoElement {
    let SidebarProps {
        lang,
        palette,
        ui_font_size,
        width,
        open_tabs,
        recent_paths,
        folder_root,
        entries,
        scanning,
        visible_limit,
        collapsed_folders,
        active_file,
        filter_input,
        filter_text,
        scroll_handle,
        open_docs_expanded,
        folder_expanded,
        recent_expanded,
        menu_open,
        menu_shortcut_hint,
        sidebar_shortcut_hint,
        workspace_shortcut_hint,
        recent_workspace_count,
    } = props;

    let SidebarCallbacks {
        on_toggle_menu,
        on_toggle_sidebar,
        on_switch_workspace,
        on_toggle_open_docs,
        on_toggle_folder,
        on_toggle_recent,
        on_new_doc,
        on_switch_doc_tab,
        on_close_doc_tab,
        on_open_folder,
        on_refresh_folder,
        on_more_files,
        on_new_file,
        on_open_entry,
        on_toggle_subdir,
    } = callbacks;

    let has_folder = folder_root.is_some();
    let soft_label = mix_rgb(palette.ink, palette.muted, 0.5);

    // Top 42px header aligned with right-pane TitleBar (supports window drag on empty space)
    let header = div()
        .h(px(42.0))
        .px(px(10.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .window_control_area(WindowControlArea::Drag)
        .child(
            div()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(
                    IconButton::new(
                        "sb-app-menu",
                        "menu",
                        if menu_shortcut_hint.is_empty() {
                            tr(lang, "chrome.menu_tooltip")
                        } else {
                            format!(
                                "{} ({})",
                                tr(lang, "chrome.menu_tooltip"),
                                menu_shortcut_hint
                            )
                        },
                        palette,
                    )
                    .compact()
                    .quiet()
                    .active(menu_open)
                    .on_click(move |_, w, cx| on_toggle_menu(w, cx)),
                ),
        )
        .child(
            div()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .flex_1()
                .min_w_0()
                .mx(px(4.0))
                .child({
                    let switch_top_cb = on_switch_workspace.clone();
                    let ws_label = folder_root
                        .map(|root| {
                            root.file_name()
                                .and_then(|n| n.to_str())
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .unwrap_or_else(|| display_path(root))
                        })
                        .unwrap_or_else(|| tr(lang, "sidebar.no_workspace_short"));
                    let ws_tooltip = match (folder_root, workspace_shortcut_hint.is_empty()) {
                        (Some(root), false) => format!(
                            "{} — {} ({})",
                            display_path(root),
                            tr(lang, "sidebar.switch_workspace"),
                            workspace_shortcut_hint
                        ),
                        (Some(root), true) => format!(
                            "{} — {}",
                            display_path(root),
                            tr(lang, "sidebar.switch_workspace")
                        ),
                        (None, false) => format!(
                            "{} ({})",
                            tr(lang, "sidebar.switch_workspace"),
                            workspace_shortcut_hint
                        ),
                        (None, true) => tr(lang, "sidebar.switch_workspace"),
                    };
                    Button::new("sb-workspace-pill")
                        .ghost()
                        .w_full()
                        .h(px(26.0))
                        .px(px(7.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .tooltip(ws_tooltip)
                        .text_color(rgb(if folder_root.is_some() {
                            palette.ink
                        } else {
                            palette.muted
                        }))
                        .on_click(move |_, w, cx| switch_top_cb(w, cx))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(rgb(if folder_root.is_some() {
                                            palette.accent
                                        } else {
                                            palette.muted
                                        }))
                                        .child(icon("folder").with_size(px(13.0))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px((ui_font_size - 0.5).max(11.5)))
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate()
                                        .child(ws_label),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_color(rgb(palette.muted))
                                        .child(icon("chevron").with_size(px(11.0))),
                                ),
                        )
                }),
        )
        .child(
            div()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(
                    IconButton::new(
                        "sb-toggle-btn",
                        "sidebar",
                        format!(
                            "{} ({})",
                            tr(lang, "menu.toggle_sidebar"),
                            sidebar_shortcut_hint
                        ),
                        palette,
                    )
                    .compact()
                    .quiet()
                    .on_click(move |_, w, cx| on_toggle_sidebar(w, cx)),
                ),
        );

    let mut body = div()
        .id("sidebar-scroll-body")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .px(px(10.0))
        .pt(px(6.0))
        .pb(px(12.0))
        .flex()
        .flex_col()
        .gap(px(4.0));

    // ── 1. Open Documents (`已打开 N`) ───────────────────────────────────────
    let open_pill_bg = if open_docs_expanded {
        Palette::hsla(palette.hover)
    } else {
        Palette::hsla_alpha(palette.ink, if palette.dark { 0.06 } else { 0.04 })
    };
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                Button::new("sb-sec-open")
                    .ghost()
                    .flex_1()
                    .min_w_0()
                    .h(px(34.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(open_pill_bg)
                    .cursor_pointer()
                    .text_color(rgb(palette.muted))
                    .on_click(move |_, w, cx| on_toggle_open_docs(w, cx))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        icon(if open_docs_expanded {
                                            "chevron"
                                        } else {
                                            "chevron-right"
                                        })
                                        .with_size(px(12.0)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(ui_font_size))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.ink))
                                            .truncate()
                                            .child(tr(lang, "sidebar.open_short")),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded_full()
                                    .bg(Palette::hsla_alpha(
                                        palette.ink,
                                        if palette.dark { 0.10 } else { 0.06 },
                                    ))
                                    .text_size(px(ui_font_size - 1.5))
                                    .text_color(rgb(palette.muted))
                                    .child(format!("{}", open_tabs.len())),
                            ),
                    ),
            )
            .child(
                IconButton::new("sb-new-doc", "file", tr(lang, "menu.new_doc"), palette)
                    .compact()
                    .quiet()
                    .on_click(move |_, w, cx| on_new_doc(w, cx)),
            ),
    );

    if open_docs_expanded {
        for (idx, doc_tab) in open_tabs.iter().enumerate() {
            let sw = on_switch_doc_tab.clone();
            let cl = on_close_doc_tab.clone();
            let active = doc_tab.active;
            let selected_bg = palette.nav_selected_bg(true);
            body = body.child(
                div()
                    .id(("sb-open-row", doc_tab.id))
                    .w_full()
                    .rounded(px(7.0))
                    .when(active, |d| d.bg(rgb(selected_bg)))
                    .hover(move |s| s.bg(rgb(if active { selected_bg } else { palette.hover })))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .pr(px(4.0))
                    .child(
                        Button::new(("sb-open-btn", doc_tab.id))
                            .ghost()
                            .h(px(30.0))
                            .flex_1()
                            .min_w_0()
                            .px(px(10.0))
                            .rounded(px(7.0))
                            .tooltip(doc_tab.tooltip.clone())
                            .cursor_pointer()
                            .on_click(move |_, w, cx| sw(idx, w, cx))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .when(doc_tab.dirty, |d| {
                                        d.child(
                                            div()
                                                .size(px(6.5))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(Palette::hsla(palette.accent)),
                                        )
                                    })
                                    .when(doc_tab.read_only, |d| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .text_color(Palette::hsla(palette.muted))
                                                .child(icon("lock").with_size(px(12.0))),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(ui_font_size))
                                            .font_weight(if active {
                                                FontWeight::MEDIUM
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(Palette::hsla(if active {
                                                palette.ink
                                            } else {
                                                palette.muted
                                            }))
                                            .child(doc_tab.label.clone()),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(("sb-open-close", doc_tab.id))
                            .ghost()
                            .size(px(22.0))
                            .p(px(0.0))
                            .rounded(px(5.0))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_color(Palette::hsla(palette.muted))
                            .tooltip(tr(lang, "tabs.close_tab"))
                            .on_click(move |_, w, cx| cl(idx, w, cx))
                            .child(icon("close").with_size(px(12.0))),
                    ),
            );
        }
    }

    body = body.child(
        div()
            .h(px(1.0))
            .mx(px(8.0))
            .my(px(8.0))
            .bg(Palette::hsla_alpha(palette.edge(), 0.42)),
    );

    // ── 2. Local Folder (`本地目录`) ──────────────────────────────────────────
    let folder_title = folder_root
        .map(|root| {
            root.file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| display_path(root))
        })
        .unwrap_or_else(|| tr(lang, "sidebar.local_folder"));

    let mut folder_hdr = div().flex().items_center().gap(px(2.0)).child(
        Button::new("sb-sec-folder")
            .ghost()
            .flex_1()
            .min_w_0()
            .h(px(32.0))
            .px(px(8.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .text_color(rgb(palette.muted))
            .on_click(move |_, w, cx| on_toggle_folder(w, cx))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        icon(if folder_expanded {
                            "chevron"
                        } else {
                            "chevron-right"
                        })
                        .with_size(px(12.0)),
                    )
                    .child(icon("folder").with_size(px(14.5)))
                    .child(
                        div()
                            .text_size(px(ui_font_size))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if has_folder { palette.ink } else { soft_label }))
                            .truncate()
                            .child(folder_title),
                    ),
            ),
    );
    if has_folder {
        folder_hdr = folder_hdr
            .child(
                IconButton::new(
                    "sb-new-file",
                    "plus",
                    tr(lang, "sidebar.new_file_btn"),
                    palette,
                )
                .compact()
                .quiet()
                .on_click(move |_, w, cx| on_new_file(w, cx)),
            )
            .child(
                IconButton::new(
                    "sb-refresh",
                    "refresh",
                    tr(lang, "sidebar.refresh_btn"),
                    palette,
                )
                .compact()
                .quiet()
                .on_click(move |_, w, cx| on_refresh_folder(w, cx)),
            );
    }
    body = body.child(folder_hdr);

    if folder_expanded {
        if let Some(root) = folder_root {
            let q = filter_text.trim().to_lowercase().replace('\\', "/");
            body = body.child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .child(UiTextField::new(filter_input).small()),
            );
            if scanning {
                body = body.child(div().px(px(10.)).text_color(rgb(palette.muted)).child(
                    if lang.is_english() {
                        "Scanning files…"
                    } else {
                        "正在扫描文件…"
                    },
                ));
            }
            let mut visible = 0;
            let mut collapsed_at_depth: Option<usize> = None;
            for (idx, entry) in entries.iter().enumerate() {
                if !q.is_empty() {
                    if entry.is_dir {
                        continue;
                    }
                    let rel_match = entry.path.strip_prefix(root).ok().is_some_and(|rel| {
                        rel.to_string_lossy()
                            .replace('\\', "/")
                            .to_lowercase()
                            .contains(&q)
                    });
                    if !entry.name.to_lowercase().contains(&q) && !rel_match {
                        continue;
                    }
                } else {
                    if let Some(cd) = collapsed_at_depth {
                        if entry.depth > cd {
                            continue;
                        }
                        collapsed_at_depth = None;
                    }
                }
                if visible >= visible_limit {
                    body = body.child(
                        Button::new("sb-more-files")
                            .ghost()
                            .w_full()
                            .child(if lang.is_english() {
                                "Show more files"
                            } else {
                                "显示更多文件"
                            })
                            .on_click(move |_, w, cx| on_more_files(w, cx)),
                    );
                    break;
                }
                visible += 1;
                let is_dir_collapsed = entry.is_dir
                    && q.is_empty()
                    && collapsed_folders
                        .iter()
                        .any(|p| same_workspace_path(p, &entry.path));
                if is_dir_collapsed {
                    collapsed_at_depth = Some(entry.depth);
                }

                let is_active = !entry.is_dir
                    && active_file.is_some_and(|p| same_workspace_path(p, &entry.path));
                let indent = if q.is_empty() {
                    (entry.depth.min(10) as f32) * 12.0
                } else {
                    0.0
                };
                let open_cb = on_open_entry.clone();
                let toggle_cb = on_toggle_subdir.clone();
                let p_clone = entry.path.clone();
                let ic = if entry.is_dir {
                    if is_dir_collapsed {
                        IconName::Folder
                    } else {
                        IconName::FolderOpen
                    }
                } else {
                    IconName::FileText
                };
                let mut row = div()
                    .id(("file-entry", idx))
                    .pl(px(10.0 + indent))
                    .pr(px(8.0))
                    .py(px(5.5))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(Palette::hsla(palette.hover)))
                    .when(is_active, |d| d.bg(rgb(palette.nav_selected_bg(true))));
                row = if entry.is_dir {
                    row.on_click(move |_, w, cx| toggle_cb(p_clone.clone(), w, cx))
                        .child(
                            div().flex_shrink_0().text_color(rgb(palette.muted)).child(
                                icon(if is_dir_collapsed {
                                    "chevron-right"
                                } else {
                                    "chevron"
                                })
                                .with_size(px(11.0)),
                            ),
                        )
                } else {
                    row.on_click(move |_, w, cx| open_cb(p_clone.clone(), w, cx))
                };
                body = body.child(
                    row.child(ui_icon(
                        ic,
                        14.0,
                        if is_active {
                            palette.accent
                        } else {
                            palette.muted
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(ui_font_size))
                            .text_color(Palette::hsla(if entry.is_dir {
                                palette.muted
                            } else {
                                palette.ink
                            }))
                            .truncate()
                            .child(entry.name.clone()),
                    ),
                );
            }
        } else {
            let open_hint_cb = on_open_folder.clone();
            let switch_hint_cb = on_switch_workspace.clone();
            let hint_color = mix_rgb(palette.ink, palette.muted, 0.55);
            body = body.child(
                div()
                    .id("sb-folder-hint")
                    .mx(px(4.0))
                    .mt(px(4.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(8.0))
                    .bg(Palette::hsla_alpha(
                        palette.ink,
                        if palette.dark { 0.04 } else { 0.025 },
                    ))
                    .border_1()
                    .border_color(Palette::hsla_alpha(palette.edge(), 0.55))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(palette.hover)))
                    .on_click(move |_, w, cx| open_hint_cb(w, cx))
                    .child(
                        div()
                            .text_size(px(ui_font_size - 0.5))
                            .text_color(rgb(hint_color))
                            .child(tr(lang, "sidebar.local_folder_hint")),
                    ),
            );
            if recent_workspace_count > 0 {
                body = body.child(
                    Button::new("sb-folder-switch-btn")
                        .ghost()
                        .mx(px(4.0))
                        .mt(px(4.0))
                        .h(px(30.0))
                        .px(px(10.0))
                        .rounded(px(7.0))
                        .cursor_pointer()
                        .text_color(rgb(palette.accent))
                        .on_click(move |_, w, cx| switch_hint_cb(w, cx))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(icon("history").with_size(px(13.0)))
                                        .child(
                                            div()
                                                .text_size(px(ui_font_size - 0.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(tr(lang, "sidebar.switch_workspace")),
                                        ),
                                )
                                .when(!workspace_shortcut_hint.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(palette.muted))
                                            .child(workspace_shortcut_hint.clone()),
                                    )
                                }),
                        ),
                );
            }
        }
    }

    body = body.child(
        div()
            .h(px(1.0))
            .mx(px(8.0))
            .my(px(8.0))
            .bg(Palette::hsla_alpha(palette.edge(), 0.42)),
    );

    // ── 3. Recent Files (`最近浏览 N`) ───────────────────────────────────────
    body = body.child(
        Button::new("sb-sec-recent")
            .ghost()
            .w_full()
            .min_w_0()
            .h(px(32.0))
            .px(px(8.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .text_color(rgb(palette.muted))
            .on_click(move |_, w, cx| on_toggle_recent(w, cx))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                icon(if recent_expanded {
                                    "chevron"
                                } else {
                                    "chevron-right"
                                })
                                .with_size(px(12.0)),
                            )
                            .child(
                                div()
                                    .text_size(px(ui_font_size))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(soft_label))
                                    .truncate()
                                    .child(tr(lang, "sidebar.recent")),
                            ),
                    )
                    .when(!recent_paths.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(Palette::hsla_alpha(
                                    palette.ink,
                                    if palette.dark { 0.08 } else { 0.05 },
                                ))
                                .text_size(px(ui_font_size - 1.5))
                                .text_color(rgb(palette.muted))
                                .child(format!("{}", recent_paths.len())),
                        )
                    }),
            ),
    );

    if recent_expanded {
        if recent_paths.is_empty() {
            body = body.child(
                div()
                    .px(px(14.0))
                    .py(px(6.0))
                    .text_size(px(ui_font_size - 0.5))
                    .text_color(Palette::hsla_alpha(palette.muted, 0.85))
                    .child(tr(lang, "sidebar.recent_empty")),
            );
        } else {
            for (idx, path) in recent_paths.iter().enumerate() {
                let open_recent = on_open_entry.clone();
                let p_clone = path.clone();
                let is_active = active_file.is_some_and(|p| p == path);
                let label = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| display_path(path));
                body = body.child(
                    Button::new(("sb-recent-item", idx))
                        .ghost()
                        .w_full()
                        .min_w_0()
                        .h(px(30.0))
                        .px(px(10.0))
                        .rounded(px(7.0))
                        .when(is_active, |b| b.bg(rgb(palette.nav_selected_bg(true))))
                        .tooltip(display_path(path))
                        .cursor_pointer()
                        .on_click(move |_, w, cx| open_recent(p_clone.clone(), w, cx))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(ui_font_size))
                                .text_color(Palette::hsla(if is_active {
                                    palette.ink
                                } else {
                                    palette.muted
                                }))
                                .child(div().truncate().child(label)),
                        ),
                );
            }
        }
    }

    div()
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(palette.rail()))
        .flex()
        .flex_col()
        .child(header)
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(body)
                .vertical_scrollbar(scroll_handle),
        )
}
