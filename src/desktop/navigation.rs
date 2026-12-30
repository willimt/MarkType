//! Full-height collapsible left sidebar: Open Documents, Local Folder tree, and Recent files.

use crate::desktop::assets::icon;
use crate::desktop::controls::IconButton;
use crate::desktop::theme::{Palette, RADIUS_LG, RADIUS_MD, mix_rgb};
use crate::desktop::ui::{ContextPathCb, PathCb, UiCb};
use crate::i18n::{UiLanguage, tr};
use crate::preferences::workspace_path_key;
use crate::storage::{FolderEntry, display_path};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AvailableSpace, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    RenderOnce, ScrollHandle, StatefulInteractiveElement, Styled, Window, WindowControlArea,
    canvas, div, px, rgb,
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
    pub pinned: bool,
}

pub(crate) struct SidebarProps<'a> {
    pub lang: UiLanguage,
    pub palette: Palette,
    pub ui_font_size: f32,
    pub width: f32,
    pub recent_paths: &'a [PathBuf],
    pub folder_root: Option<&'a Path>,
    pub entries: &'a [FolderEntry],
    pub scanning: bool,
    pub visible_limit: usize,
    pub collapsed_folders: &'a HashSet<PathBuf>,
    pub pinned_files: &'a [PathBuf],
    pub active_file: Option<&'a Path>,
    pub context_target: Option<&'a Path>,
    pub scroll_handle: &'a ScrollHandle,
    pub recent_expanded: bool,
    pub menu_open: bool,
    pub menu_shortcut_hint: String,
    pub sidebar_shortcut_hint: String,
    pub workspace_shortcut_hint: String,
    pub settings_shortcut_hint: String,
    pub command_palette_shortcut_hint: String,
    pub recent_workspace_count: usize,
}

pub(crate) struct SidebarCallbacks {
    pub on_toggle_menu: UiCb,
    pub on_toggle_sidebar: UiCb,
    pub on_switch_workspace: UiCb,
    pub on_toggle_recent: UiCb,
    pub on_new_doc: UiCb,
    pub on_open_folder: UiCb,
    pub on_refresh_folder: UiCb,
    pub on_more_files: UiCb,
    pub on_new_file: UiCb,
    pub on_open_entry: PathCb,
    pub on_toggle_subdir: PathCb,
    pub on_context_menu: ContextPathCb,
    pub on_remove_recent: PathCb,
    pub on_clear_recent: UiCb,
    pub on_open_settings: UiCb,
    pub on_open_command_palette: UiCb,
}

struct FolderItem {
    index: usize,
    collapsed: bool,
    active: bool,
    pinned: bool,
}

fn folder_items(
    root: &Path,
    entries: &[FolderEntry],
    collapsed_folders: &HashSet<PathBuf>,
    pinned_files: &[PathBuf],
    active_file: Option<&Path>,
    query: &str,
    limit: usize,
) -> Vec<FolderItem> {
    let active = active_file.map(workspace_path_key);
    let collapsed: HashSet<_> = if query.is_empty() {
        collapsed_folders
            .iter()
            .map(|p| workspace_path_key(p))
            .collect()
    } else {
        HashSet::new()
    };
    let pinned_keys: HashSet<_> = pinned_files.iter().map(|p| workspace_path_key(p)).collect();
    let mut emitted_pinned: HashSet<PathBuf> = HashSet::new();
    let mut items = Vec::new();
    if !pinned_keys.is_empty() {
        let mut by_key = std::collections::HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            if !entry.is_dir {
                let key = workspace_path_key(&entry.path);
                if pinned_keys.contains(&key) {
                    by_key.entry(key).or_insert(index);
                }
            }
        }
        for pinned_path in pinned_files {
            let key = workspace_path_key(pinned_path);
            if let Some(&index) = by_key.get(&key)
                && emitted_pinned.insert(key.clone())
            {
                let entry = &entries[index];
                if !query.is_empty()
                    && !entry.name.to_lowercase().contains(query)
                    && !entry.path.strip_prefix(root).is_ok_and(|rel| {
                        rel.to_string_lossy()
                            .replace('\\', "/")
                            .to_lowercase()
                            .contains(query)
                    })
                {
                    continue;
                }
                items.push(FolderItem {
                    index,
                    collapsed: false,
                    active: active.as_ref().is_some_and(|p| *p == key),
                    pinned: true,
                });
                if items.len() > limit {
                    return items;
                }
            }
        }
    }
    let mut hidden_below = None;
    for (index, entry) in entries.iter().enumerate() {
        if hidden_below.is_some_and(|depth| entry.depth > depth) {
            continue;
        }
        if !entry.is_dir && !emitted_pinned.is_empty() {
            let key = workspace_path_key(&entry.path);
            if emitted_pinned.contains(&key) {
                continue;
            }
        }
        if !query.is_empty()
            && (entry.is_dir
                || (!entry.name.to_lowercase().contains(query)
                    && !entry.path.strip_prefix(root).is_ok_and(|rel| {
                        rel.to_string_lossy()
                            .replace('\\', "/")
                            .to_lowercase()
                            .contains(query)
                    })))
        {
            continue;
        }
        let folded = entry.is_dir
            && !collapsed.is_empty()
            && collapsed.contains(&workspace_path_key(&entry.path));
        hidden_below = folded.then_some(entry.depth);
        items.push(FolderItem {
            index,
            collapsed: folded,
            active: !entry.is_dir
                && active
                    .as_ref()
                    .is_some_and(|p| *p == workspace_path_key(&entry.path)),
            pinned: false,
        });
        // Keep one extra match to decide whether to show the pagination button.
        if items.len() > limit {
            break;
        }
    }
    items
}

#[derive(IntoElement)]
struct FolderRow {
    item: FolderItem,
    entry: FolderEntry,
    indent: f32,
    palette: Palette,
    font_size: f32,
    context_highlighted: bool,
    action: PathCb,
    on_context_menu: ContextPathCb,
}

const FILE_ICON_SIZE: f32 = 14.0;
const FILE_ROW_PADDING: f32 = 6.0;

/// Strip `.md` / `.markdown` for cleaner editorial display names; surface other
/// short extensions (e.g. `JSON`, `PNG`, `PDF`) as quiet trailing badges.
fn split_sidebar_display_name(name: &str) -> (String, Option<String>) {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return (name.to_owned(), None);
    };
    if stem.is_empty() || ext.is_empty() {
        return (name.to_owned(), None);
    }
    let ext_lower = ext.to_ascii_lowercase();
    if matches!(ext_lower.as_str(), "md" | "markdown") {
        return (stem.to_owned(), None);
    }
    if ext.len() <= 5 && ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return (stem.to_owned(), Some(ext.to_ascii_uppercase()));
    }
    (name.to_owned(), None)
}

impl FolderRow {
    fn element(self) -> impl IntoElement + Styled {
        let Self {
            item,
            entry,
            indent,
            palette,
            font_size,
            context_highlighted,
            action,
            on_context_menu,
        } = self;
        let icon_name = if !entry.is_dir {
            IconName::FileText
        } else if item.collapsed {
            IconName::Folder
        } else {
            IconName::FolderOpen
        };
        let (display_name, ext_badge) = if entry.is_dir {
            (entry.name.clone(), None)
        } else {
            split_sidebar_display_name(&entry.name)
        };
        let icon_color = if entry.is_dir {
            Palette::hsla(palette.info())
        } else if item.active {
            Palette::hsla(palette.accent)
        } else {
            Palette::hsla_alpha(palette.muted, 0.72)
        };
        let path_click = entry.path.clone();
        let path_ctx = entry.path.clone();
        let is_dir = entry.is_dir;
        let is_pinned = item.pinned;
        div()
            .id(("file-entry", item.index))
            .pl(px(10.0 + indent))
            .pr(px(10.0))
            .py(px(FILE_ROW_PADDING))
            .rounded(px(RADIUS_LG))
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .hover(move |s| s.bg(Palette::hsla(palette.hover)))
            .when(item.active, |d| d.bg(rgb(palette.nav_selected_bg(true))))
            .when(context_highlighted && !item.active, |d| {
                d.bg(Palette::hsla(palette.hover))
            })
            .on_click(move |_, w, cx| action(path_click.clone(), w, cx))
            .on_mouse_down(MouseButton::Right, move |ev, w, cx| {
                cx.stop_propagation();
                on_context_menu(path_ctx.clone(), is_dir, false, ev.position, w, cx);
            })
            .when(entry.is_dir, |row| {
                row.child(
                    div().flex_shrink_0().text_color(rgb(palette.muted)).child(
                        icon(if item.collapsed {
                            "chevron-right"
                        } else {
                            "chevron"
                        })
                        .with_size(px(11.0)),
                    ),
                )
            })
            .child(
                gpui_kit::svg()
                    .path(icon_name.path())
                    .flex_shrink_0()
                    .size(px(FILE_ICON_SIZE))
                    .text_color(icon_color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(font_size))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(Palette::hsla(palette.ink))
                    .truncate()
                    .child(display_name),
            )
            .when(is_pinned, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_color(Palette::hsla_alpha(palette.muted, 0.7))
                        .child(icon("pin").with_size(px(11.5))),
                )
            })
            .when_some(ext_badge, |row, badge| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .px(px(4.5))
                        .py(px(0.5))
                        .rounded(px(4.0))
                        .bg(Palette::hsla_alpha(
                            palette.ink,
                            if palette.dark { 0.08 } else { 0.045 },
                        ))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Palette::hsla_alpha(palette.muted, 0.85))
                        .child(badge),
                )
            })
    }
}

impl RenderOnce for FolderRow {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // Match GPUI's single-line text measurement, including fractional DPI.
        // The parent still owns all scrolling and the gaps between rows.
        let line = window
            .text_style()
            .line_height
            .to_pixels(px(self.font_size).into(), window.rem_size());
        let height = window.pixel_snap(line).max(px(FILE_ICON_SIZE)) + px(2.0 * FILE_ROW_PADDING);
        canvas(
            move |bounds, window, cx| {
                // Use this frame's clip (including GPUI's overscan), even on a scrollbar jump.
                if !bounds.intersects(&window.content_mask().bounds) {
                    return None;
                }
                let mut row = self
                    .element()
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .into_any_element();
                row.prepaint_as_root(
                    bounds.origin,
                    bounds.size.map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                Some(row)
            },
            |_, row, window, cx| {
                if let Some(mut row) = row {
                    row.paint(window, cx);
                }
            },
        )
        .h(height)
        .w_full()
        .flex_shrink_0()
    }
}

pub(crate) fn render_sidebar(
    props: SidebarProps<'_>,
    callbacks: SidebarCallbacks,
) -> impl IntoElement + use<> {
    let SidebarProps {
        lang,
        palette,
        ui_font_size,
        width,
        recent_paths,
        folder_root,
        entries,
        scanning,
        visible_limit,
        collapsed_folders,
        pinned_files,
        active_file,
        context_target,
        scroll_handle,
        recent_expanded,
        menu_open,
        menu_shortcut_hint,
        sidebar_shortcut_hint,
        workspace_shortcut_hint,
        settings_shortcut_hint,
        command_palette_shortcut_hint,
        recent_workspace_count,
    } = props;

    let SidebarCallbacks {
        on_toggle_menu,
        on_toggle_sidebar,
        on_switch_workspace,
        on_toggle_recent,
        on_new_doc,
        on_open_folder,
        on_refresh_folder,
        on_more_files,
        on_new_file,
        on_open_entry,
        on_toggle_subdir,
        on_context_menu,
        on_remove_recent,
        on_clear_recent,
        on_open_settings,
        on_open_command_palette,
    } = callbacks;

    let has_folder = folder_root.is_some();
    let soft_label = mix_rgb(palette.ink, palette.muted, 0.5);

    // Row 1: 38px top chrome strip aligned with the document sheet header (draggable)
    let top_chrome = div()
        .h(px(38.0))
        .px(px(10.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .window_control_area(WindowControlArea::Drag)
        .child(
            div()
                .occlude()
                .flex()
                .items_center()
                .gap(px(2.0))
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
                )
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

    let search_tip = if command_palette_shortcut_hint.is_empty() {
        tr(lang, "menu.command_palette")
    } else {
        format!(
            "{} ({})",
            tr(lang, "menu.command_palette"),
            command_palette_shortcut_hint
        )
    };
    let top_new_tip = if has_folder {
        tr(lang, "sidebar.new_file_btn")
    } else {
        tr(lang, "menu.new_doc")
    };
    let on_top_new = if has_folder {
        on_new_file.clone()
    } else {
        on_new_doc.clone()
    };

    // Row 2: Workspace switcher + Quick Search + New Note (Plinth rhythm)
    let workspace_bar = div()
        .flex_shrink_0()
        .px(px(10.0))
        .pt(px(2.0))
        .pb(px(6.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .child(div().flex_1().min_w_0().flex().items_center().child({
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
                .max_w_full()
                .min_w_0()
                .h(px(30.0))
                .px(px(6.0))
                .rounded(px(RADIUS_MD))
                .cursor_pointer()
                .tooltip(ws_tooltip)
                .text_color(rgb(if has_folder {
                    palette.ink
                } else {
                    palette.muted
                }))
                .on_click(move |_, w, cx| switch_top_cb(w, cx))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(rgb(if has_folder {
                                    palette.info()
                                } else {
                                    palette.muted
                                }))
                                .child(icon("folder").with_size(px(14.0))),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(ui_font_size))
                                .font_weight(FontWeight::SEMIBOLD)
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
        }))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    IconButton::new("sb-top-search", "search", search_tip, palette)
                        .compact()
                        .quiet()
                        .on_click(move |_, w, cx| on_open_command_palette(w, cx)),
                )
                .child(
                    IconButton::new("sb-top-new", "edit", top_new_tip, palette)
                        .compact()
                        .quiet()
                        .on_click(move |_, w, cx| on_top_new(w, cx)),
                ),
        );

    let mut body = div()
        .id("sidebar-scroll-body")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .px(px(10.0))
        .pt(px(2.0))
        .pb(px(12.0))
        .flex()
        .flex_col()
        .gap(px(2.0));

    // ── Documents Section (Plinth flat header, no filter box) ────────────────
    let mut folder_section = div().flex().flex_col().gap(px(2.0));
    let folder_title = if has_folder {
        if lang.is_english() {
            "Documents".to_owned()
        } else {
            "文档".to_owned()
        }
    } else {
        tr(lang, "sidebar.local_folder")
    };
    let mut folder_hdr = div()
        .px(px(6.0))
        .pt(px(8.0))
        .pb(px(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px((ui_font_size - 1.0).max(12.0)))
                .font_weight(FontWeight::NORMAL)
                .text_color(Palette::hsla(palette.muted))
                .truncate()
                .child(folder_title),
        );
    if has_folder {
        folder_hdr = folder_hdr.child(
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
    folder_section = folder_section.child(folder_hdr);
    if let Some(root) = folder_root {
        if scanning {
            folder_section =
                folder_section.child(div().px(px(10.)).text_color(rgb(palette.muted)).child(
                    if lang.is_english() {
                        "Scanning files…"
                    } else {
                        "正在扫描文件…"
                    },
                ));
        }
        let items = folder_items(
            root,
            entries,
            collapsed_folders,
            pinned_files,
            active_file,
            "",
            visible_limit,
        );
        let ctx_key = context_target.map(workspace_path_key);
        if !scanning && items.is_empty() {
            folder_section = folder_section.child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(12.5))
                    .text_color(rgb(palette.muted))
                    .child(tr(lang, "sidebar.empty_folder")),
            );
        }
        let more = items.len() > visible_limit;
        let clip_rows = items.len() > 64;
        for item in items.into_iter().take(visible_limit) {
            let entry = &entries[item.index];
            let context_highlighted = ctx_key
                .as_ref()
                .is_some_and(|k| *k == workspace_path_key(&entry.path));
            let indent = if item.pinned {
                0.0
            } else {
                (entry.depth.min(10) as f32) * 14.0
            };
            let row = FolderRow {
                item,
                entry: entry.clone(),
                indent,
                palette,
                font_size: ui_font_size,
                context_highlighted,
                action: if entry.is_dir {
                    on_toggle_subdir.clone()
                } else {
                    on_open_entry.clone()
                },
                on_context_menu: on_context_menu.clone(),
            };
            folder_section = if clip_rows {
                folder_section.child(row)
            } else {
                folder_section.child(row.element())
            };
        }
        if more {
            folder_section = folder_section.child(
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
        }
    } else {
        let open_hint_cb = on_open_folder.clone();
        let switch_hint_cb = on_switch_workspace.clone();
        folder_section = folder_section.child(
            div()
                .id("sb-folder-hint")
                .mx(px(2.0))
                .mt(px(2.0))
                .px(px(10.0))
                .py(px(12.0))
                .rounded(px(8.0))
                .bg(rgb(palette.paper))
                .border_1()
                .border_color(palette.hairline_border())
                .flex()
                .flex_col()
                .gap(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(palette.hover)))
                .on_click(move |_, w, cx| open_hint_cb(w, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(ui_font_size))
                        .text_color(rgb(palette.ink))
                        .child(icon("folder").with_size(px(15.)))
                        .child(tr(lang, "sidebar.local_folder_hint")),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(19.))
                        .text_color(rgb(palette.muted))
                        .child(tr(lang, "sidebar.folder_tip")),
                ),
        );
        if recent_workspace_count > 0 {
            folder_section = folder_section.child(
                Button::new("sb-folder-switch-btn")
                    .ghost()
                    .mx(px(4.0))
                    .mt(px(4.0))
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(RADIUS_MD))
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

    body = body.child(folder_section);

    // ── Recent Files (shown only when non-empty) ─────────────────────────────
    if !recent_paths.is_empty() {
        body = body.child(
            div()
                .pt(px(14.0))
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    Button::new("sb-sec-recent")
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .h(px(26.0))
                        .px(px(6.0))
                        .rounded(px(RADIUS_MD))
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
                                        .gap(px(5.0))
                                        .child(
                                            icon(if recent_expanded {
                                                "chevron"
                                            } else {
                                                "chevron-right"
                                            })
                                            .with_size(px(11.0)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px((ui_font_size - 1.0).max(11.5)))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(soft_label))
                                                .truncate()
                                                .child(tr(lang, "sidebar.recent")),
                                        ),
                                )
                                .child(
                                    div()
                                        .px(px(4.0))
                                        .text_size(px((ui_font_size - 1.5).max(11.0)))
                                        .text_color(Palette::hsla_alpha(palette.muted, 0.80))
                                        .child(format!("{}", recent_paths.len())),
                                ),
                        ),
                )
                .child(
                    Button::new("sb-recent-clear")
                        .ghost()
                        .h(px(24.0))
                        .px(px(6.0))
                        .rounded(px(RADIUS_MD))
                        .cursor_pointer()
                        .on_click(move |_, w, cx| {
                            cx.stop_propagation();
                            on_clear_recent(w, cx);
                        })
                        .child(
                            div()
                                .text_size(px((ui_font_size - 1.5).max(11.0)))
                                .text_color(rgb(palette.muted))
                                .child(if lang.is_english() { "Clear" } else { "清空" }),
                        ),
                ),
        );

        if recent_expanded {
            let ctx_key = context_target.map(workspace_path_key);
            for (idx, path) in recent_paths.iter().enumerate() {
                let open_recent = on_open_entry.clone();
                let remove_recent = on_remove_recent.clone();
                let on_ctx_recent = on_context_menu.clone();
                let p_clone = path.clone();
                let p_rm = path.clone();
                let p_ctx = path.clone();
                let is_active = active_file.is_some_and(|p| p == path);
                let is_ctx = ctx_key
                    .as_ref()
                    .is_some_and(|k| *k == workspace_path_key(path));
                let selected_bg = palette.nav_selected_bg(true);
                let raw_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| display_path(path));
                let (label, _) = split_sidebar_display_name(&raw_name);
                body = body.child(
                    div()
                        .id(("sb-recent-row", idx))
                        .w_full()
                        .rounded(px(RADIUS_LG))
                        .when(is_active, |d| d.bg(rgb(selected_bg)))
                        .when(is_ctx && !is_active, |d| d.bg(Palette::hsla(palette.hover)))
                        .hover(move |s| {
                            s.bg(rgb(if is_active {
                                selected_bg
                            } else {
                                palette.hover
                            }))
                        })
                        .on_mouse_down(MouseButton::Right, move |ev, w, cx| {
                            cx.stop_propagation();
                            on_ctx_recent(p_ctx.clone(), false, true, ev.position, w, cx);
                        })
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .pr(px(4.0))
                        .child(
                            Button::new(("sb-recent-item", idx))
                                .ghost()
                                .flex_1()
                                .min_w_0()
                                .h(px(30.0))
                                .px(px(10.0))
                                .rounded(px(RADIUS_LG))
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
                        )
                        .child(
                            Button::new(("sb-recent-rm", idx))
                                .ghost()
                                .w(px(22.0))
                                .h(px(22.0))
                                .p(px(0.0))
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .tooltip(if lang.is_english() {
                                    "Remove from recent"
                                } else {
                                    "从最近列表中移除"
                                })
                                .on_click(move |_, w, cx| {
                                    cx.stop_propagation();
                                    remove_recent(p_rm.clone(), w, cx);
                                })
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(rgb(palette.muted))
                                        .child("×"),
                                ),
                        ),
                );
            }
        }
    }

    let settings_tip = if settings_shortcut_hint.is_empty() {
        tr(lang, "settings.title")
    } else {
        format!(
            "{} ({})",
            tr(lang, "settings.title"),
            settings_shortcut_hint
        )
    };
    let footer = div()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(8.0))
        .flex()
        .items_center()
        .child(
            Button::new("sb-footer-settings")
                .ghost()
                .h(px(28.0))
                .px(px(6.0))
                .rounded(px(RADIUS_MD))
                .cursor_pointer()
                .text_color(rgb(palette.muted))
                .tooltip(settings_tip)
                .on_click(move |_, w, cx| on_open_settings(w, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .text_size(px((ui_font_size - 0.5).max(12.0)))
                        .child(icon("settings").with_size(px(14.0)))
                        .child(tr(lang, "settings.title")),
                ),
        );

    div()
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(palette.shell_frame()))
        .flex()
        .flex_col()
        .child(top_chrome)
        .child(workspace_bar)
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
        .child(footer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, depth: usize, is_dir: bool) -> FolderEntry {
        let path = PathBuf::from(path);
        FolderEntry {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            path,
            depth,
            is_dir,
        }
    }

    #[test]
    fn folded_and_filtered_pages_keep_original_file_indices() {
        let root = Path::new("docs");
        let entries = [
            entry("docs/A", 0, true),
            entry("docs/A/sub", 1, true),
            entry("docs/A/sub/Hidden.md", 2, false),
            entry("docs/B", 0, true),
            entry("docs/B/Visible.md", 1, false),
            entry("docs/B/Other.md", 1, false),
        ];
        let collapsed = HashSet::from([entries[0].path.clone(), entries[1].path.clone()]);
        let active = Some(entries[4].path.as_path());
        let page = folder_items(root, &entries, &collapsed, &[], active, "", 3);
        assert_eq!(
            page.iter().map(|i| i.index).collect::<Vec<_>>(),
            [0, 3, 4, 5]
        );
        assert!(page[0].collapsed);
        assert!(!page[1].collapsed);
        assert!(page[2].active);
        assert!(!page[3].active);
        let results = folder_items(root, &entries, &collapsed, &[], active, "sub/hid", 3);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].index, 2);
    }

    #[test]
    fn sidebar_display_name_strips_markdown_ext_and_extracts_badges() {
        assert_eq!(
            split_sidebar_display_name("Architecture.md"),
            ("Architecture".to_owned(), None)
        );
        assert_eq!(
            split_sidebar_display_name("README.MARKDOWN"),
            ("README".to_owned(), None)
        );
        assert_eq!(
            split_sidebar_display_name("config.json"),
            ("config".to_owned(), Some("JSON".to_owned()))
        );
        assert_eq!(
            split_sidebar_display_name(".gitignore"),
            (".gitignore".to_owned(), None)
        );
        assert_eq!(split_sidebar_display_name(".md"), (".md".to_owned(), None));
        assert_eq!(
            split_sidebar_display_name("notes"),
            ("notes".to_owned(), None)
        );
    }

    #[test]
    fn switching_the_active_file_does_not_shift_long_sidebar_pages() {
        let entries: Vec<_> = (0..300)
            .map(|i| entry(&format!("docs/{i}.md"), 0, false))
            .collect();
        for active in [0, 203, 249, 299] {
            let page = folder_items(
                Path::new("docs"),
                &entries,
                &HashSet::new(),
                &[],
                Some(&entries[active].path),
                "",
                250,
            );
            assert_eq!(page.len(), 251);
            for (i, item) in page.iter().enumerate() {
                assert_eq!(item.index, i);
                assert_eq!(item.active, i == active);
            }
        }
    }

    #[test]
    fn pinned_files_appear_once_at_top_with_pinned_flag() {
        let root = Path::new("docs");
        let entries = [
            entry("docs/A", 0, true),
            entry("docs/A/sub.md", 1, false),
            entry("docs/top.md", 0, false),
            entry("docs/other.md", 0, false),
        ];
        let collapsed = HashSet::from([entries[0].path.clone()]);
        let pinned = [entries[1].path.clone()];
        let page = folder_items(root, &entries, &collapsed, &pinned, None, "", 10);
        assert_eq!(
            page.iter().map(|i| i.index).collect::<Vec<_>>(),
            [1, 0, 2, 3]
        );
        assert!(page[0].pinned);
        assert!(!page[1].pinned);
        assert!(!page[2].pinned);
        assert!(!page[3].pinned);
    }
}
