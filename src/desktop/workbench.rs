//! Main MarkType desktop workbench: TitleBar, conditional tab strip, sidebar,
//! canvas, find/replace, command palette, export & settings modals, recovery, and dialogs.

use crate::desktop::assets::icon;
use crate::desktop::controls::IconButton;
use crate::desktop::export_dialog::gallery::{GalleryAction, Pane as GalleryPane};
use crate::desktop::export_dialog::{
    ExportDialogState, ExportFormat, TemplateChoices, render_export_dialog,
};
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
    CODE_FONT_CANDIDATES, PROSE_FONT_CANDIDATES, Palette, ProseFontPreset, RADIUS_LG, RADIUS_MD,
    RADIUS_XL, THEME_FAMILIES, UI_FONT_CANDIDATES, custom_themes_dir, font_is_installed,
    installed_fonts, invalidate_custom_theme_cache, list_custom_themes, mix_rgb, resolve_code_font,
    resolve_palette, resolve_prose_font, resolve_ui_font, suggested_fonts,
};
use crate::desktop::ui::{
    ButtonTone, FeedbackTone, UiButton, UiCb, UiDialog, UiInlineNotice, UiKbd, UiMenu, UiMenuRow,
    UiTextField, UiToast, ui_icon,
};
use crate::desktop::updater::{
    DownloadProgress, UpdateError, UpdateState, check_latest_release, cleanup_old_updates,
    default_updates_dir, download_and_stage_update, format_bytes, launch_staged_update,
};
use crate::desktop::writer::{Changed, LightboxContent, PreparedDocument, Writer, WriterViewport};
use crate::export::html::{HtmlExportOptions, export_to_html_with_report};
use crate::export::typst::{
    TypstExportRequest, default_metadata_for_doc, export_targets_template_dir,
    frontmatter::parse_frontmatter,
    run_selected_export,
    templates::{scan_templates, user_templates_dir},
};
use crate::i18n::{tr, tr_count, tr_name};
use crate::mv_core::document::DocumentStats;
use crate::preferences::{
    AppearanceMode, CUSTOMIZABLE_SHORTCUTS, DEFAULT_SIDEBAR_WIDTH, DEFAULT_TOC_WIDTH,
    LineEndingPref, MAX_SIDEBAR_WIDTH, MAX_TOC_WIDTH, MIN_SIDEBAR_WIDTH, MIN_TOC_WIDTH,
    Preferences, TocPosition, WorkspaceSession, format_shortcut_display, match_workspace_query,
    normalize_workspace_path, read_preferences, reserve_update_check, same_workspace_path,
    save_preference_changes,
};
use crate::projection::ViewMode;
use crate::search::{compile_pattern, find_matches};
use crate::session::{RecoveryDoc, RecoveryJournal, default_app_data_dir};
use crate::storage::{
    FileSnapshot, FolderEntry, StorageError, display_path, read_markdown_file, save_image_in,
    write_atomic_file,
};
use crate::updater::{
    CURRENT_VERSION, GITHUB_REPO, InstallKind, RELEASES_PAGE_URL, ReleaseInfo, should_auto_check,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{IndentInline, InputEvent, InputState, OutdentInline};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{Disableable, Sizable, TitleBar};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, ClipboardItem, Context, Div, Entity, ExternalPaths,
    FocusHandle, Focusable, FontWeight, Image, ImageFormat, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, PathBuilder,
    PathPromptOptions, Pixels, Point, Render, ScrollEvent, ScrollHandle,
    StatefulInteractiveElement, Styled, StyledImage, Subscription, Window, canvas, div, point, px,
    rgb, transparent_black,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

const WELCOME_SAMPLE_ZH: &str = include_str!("../../assets/welcome/zh.md");
const WELCOME_SAMPLE_EN: &str = include_str!("../../assets/welcome/en.md");

const MAX_OPEN_TABS: usize = crate::session::MAX_RECOVERY_DOCS;
const FOLDER_PAGE: usize = 250;
const PANEL_DIVIDER_WIDTH: f32 = 6.0;
// A default-width panel leaves a standard 640px writing column and a divider.
const DOCKED_TOC_MIN_WIDTH: f32 = 640.0 + DEFAULT_TOC_WIDTH + PANEL_DIVIDER_WIDTH;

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

fn resolve_link_path(candidate: PathBuf) -> Option<PathBuf> {
    if candidate.is_dir() || candidate.is_file() {
        return Some(candidate);
    }
    if candidate.extension().is_none()
        && !candidate.as_os_str().as_encoded_bytes().ends_with(b"/")
        && !candidate.as_os_str().as_encoded_bytes().ends_with(b"\\")
        && matches!(std::fs::symlink_metadata(&candidate),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        let markdown = candidate.with_extension("md");
        return markdown.is_file().then_some(markdown);
    }
    None
}

fn export_overwrites_document<'a>(
    dest: &Path,
    source: Option<&'a Path>,
    open_paths: impl Iterator<Item = &'a Path>,
) -> bool {
    source
        .into_iter()
        .chain(open_paths)
        .any(|path| Workbench::same_file_path(dest, path))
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

fn strip_markdown_ext_for_display(name: &str) -> &str {
    if let Some((stem, ext)) = name.rsplit_once('.')
        && !stem.is_empty()
        && (ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
    {
        stem
    } else {
        name
    }
}

pub(crate) fn format_titlebar_tab_label(label: &str) -> String {
    if let Some((name, disambiguator)) = label.split_once(" — ") {
        format!("{} — {disambiguator}", strip_markdown_ext_for_display(name))
    } else {
        strip_markdown_ext_for_display(label).to_owned()
    }
}

const PLINTH_TAB_FILLET_R: f32 = 8.0;
const PLINTH_TAB_TOP_R: f32 = 9.0;
const BEZIER_KAPPA: f32 = 0.552_284_8;

fn paint_plinth_active_tab(
    bounds: Bounds<Pixels>,
    paper_rgb: u32,
    border_rgb: u32,
    window: &mut Window,
) {
    let l = f32::from(bounds.left());
    let r = f32::from(bounds.right());
    let t = f32::from(bounds.top());
    let b = f32::from(bounds.bottom());
    let w = r - l;
    let h = b - t;
    if w < 8.0 || h < 8.0 {
        return;
    }

    let rf = PLINTH_TAB_FILLET_R.min(w * 0.25).min(h * 0.42);
    let rt = PLINTH_TAB_TOP_R
        .min((w - 2.0 * rf) * 0.45)
        .min((h - rf) * 0.85);
    let y_line = b - 0.5;
    let y_top = t + 0.5;
    let xl = l + rf + 0.5;
    let xr = r - rf - 0.5;
    let dx_l = xl - l;
    let dx_r = r - xr;

    let trace_tab_outline = |pb: &mut PathBuilder| {
        pb.cubic_bezier_to(
            point(px(xl), px(y_line - rf)),
            point(px(l + dx_l * BEZIER_KAPPA), px(y_line)),
            point(px(xl), px(y_line - rf * (1.0 - BEZIER_KAPPA))),
        );
        pb.line_to(point(px(xl), px(y_top + rt)));
        pb.cubic_bezier_to(
            point(px(xl + rt), px(y_top)),
            point(px(xl), px(y_top + rt * (1.0 - BEZIER_KAPPA))),
            point(px(xl + rt * (1.0 - BEZIER_KAPPA)), px(y_top)),
        );
        pb.line_to(point(px(xr - rt), px(y_top)));
        pb.cubic_bezier_to(
            point(px(xr), px(y_top + rt)),
            point(px(xr - rt * (1.0 - BEZIER_KAPPA)), px(y_top)),
            point(px(xr), px(y_top + rt * (1.0 - BEZIER_KAPPA))),
        );
        pb.line_to(point(px(xr), px(y_line - rf)));
        pb.cubic_bezier_to(
            point(px(r), px(y_line)),
            point(px(xr), px(y_line - rf * (1.0 - BEZIER_KAPPA))),
            point(px(r - dx_r * BEZIER_KAPPA), px(y_line)),
        );
    };

    let mut fill_pb = PathBuilder::fill();
    fill_pb.move_to(point(px(l), px(b)));
    fill_pb.line_to(point(px(l), px(y_line)));
    trace_tab_outline(&mut fill_pb);
    fill_pb.line_to(point(px(r), px(b)));
    fill_pb.close();
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, rgb(paper_rgb));
    }

    let mut stroke_pb = PathBuilder::stroke(px(1.0));
    stroke_pb.move_to(point(px(l), px(y_line)));
    trace_tab_outline(&mut stroke_pb);
    if let Ok(path) = stroke_pb.build() {
        window.paint_path(path, rgb(border_rgb));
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

/// Dismiss the innermost active overlay / popover on Escape; returns `true` if handled.
pub(crate) fn step_escape_overlay(
    overlay: &mut OverlayKind,
    recording_shortcut: &mut Option<String>,
    open_font_picker: &mut Option<usize>,
) -> bool {
    if overlay.restore_pending_images().is_some() {
        return true;
    }
    if let OverlayKind::S3Config(form) = overlay {
        if !form.dismiss_confirmation() {
            *overlay = form.back();
        }
        return true;
    }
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
    if matches!(overlay, OverlayKind::ResetDefaultsConfirm) {
        *overlay = OverlayKind::Settings(SettingsTab::General);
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

mod code_lang;
mod find;
mod image_drop;
mod image_properties;
mod image_tools;
mod knowledge;
mod markdown_spans;
mod publish;
mod revisions;
mod tab_drag;
mod tabs;
mod toolbox;
mod writing;
use toolbox::Tool;
mod open;
mod palette;
mod pdf_preview;
mod pending_images;
mod s3_config;
mod s3_form;
mod save;
mod template_gallery;
mod toc;
mod workspace;

use open::PreparedTab;
use pending_images::PendingImageAction;
use save::{AfterSave, SaveQueue};
pub(crate) use toc::{clamp_toc_width, resolve_active_toc_heading};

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
    restore_guard: Option<save::RestoreGuard>,
    last_auto_history_at: Option<Instant>,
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
            v.draft_assets
                .retain(|rel| !crate::storage::draft_image_referenced(&content, rel));
            if v.accept_saved_markdown(&content) {
                cx.emit(Changed::Text);
                cx.notify();
            }
        });
        self.file = Some(snap);
        self.saved = SavedText::new(content);
        self.conflict = false;
        self.recovered = false;
        self.restore_guard = None;
        self.is_initial_welcome = false;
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
        tab_id: usize,
        anchor: Point<Pixels>,
    },
    SidebarContextMenu {
        path: PathBuf,
        is_dir: bool,
        from_recent: bool,
        anchor: Point<Pixels>,
    },
    DeleteFileConfirm {
        path: PathBuf,
    },
    EditorContextMenu(Point<Pixels>),
    CommandPalette,
    WorkspaceSwitcher,
    Toolbox,
    ChooseReference,
    Knowledge,
    Publish,
    ImageTools,
    Writing,
    Revisions,
    ShortcutsHelp,
    Settings(SettingsTab),
    Export,
    LinkDialog,
    CodeLanguage {
        writer_id: gpui_kit::EntityId,
        node_pos: usize,
        anchor: Point<Pixels>,
        current: String,
    },
    ImageProperties(image_properties::ImageProperties),
    S3Config(Box<s3_form::S3Form>),
    ImageDrop(Rc<image_drop::DroppedImages>),
    ImageUploadResult,
    PendingImages {
        action: PendingImageAction,
        previous: Box<OverlayKind>,
    },
    Lightbox(LightboxContent),
    CloseConfirm {
        tab_id: usize,
    },
    ExitConfirm,
    ConflictDialog {
        tab_id: usize,
        pending: SaveQueue,
    },
    ResetDefaultsConfirm,
    UpdateDialog,
}

#[derive(Clone, Copy, Debug)]
struct TocResizeDrag {
    start_x: f32,
    start_width: f32,
    on_right: bool,
}

#[derive(Clone, Copy, Debug)]
struct ReferenceResizeDrag {
    start_x: f32,
    start_width: f32,
    available: f32,
}

#[derive(Clone, Copy, Debug)]
struct SidebarResizeDrag {
    start_x: f32,
    start_width: f32,
}

pub struct Workbench {
    tools: toolbox::ToolState,
    knowledge: knowledge::Knowledge,
    publish: publish::PublishTools,
    image_tools: image_tools::ImageTools,
    writing: writing::Writing,
    revisions: revisions::Revisions,
    preview: bool,
    app_data_dir: PathBuf,
    prefs: Preferences,
    prefs_at_last_save: Preferences,
    prefs_error: Option<String>,
    tabs: Vec<TabState>,
    active_tab: usize,
    next_tab_id: usize,
    hovered_tab: Option<usize>,
    sidebar_open: bool,
    sidebar_recent_expanded: bool,
    sidebar_resizing: Option<SidebarResizeDrag>,
    sidebar_resize_hover: bool,
    toc_pinned: bool,
    toc_narrow_open: bool,
    was_wide_canvas: bool,
    toc_hover: bool,
    toc_resizing: Option<TocResizeDrag>,
    toc_resize_hover: bool,
    reference_resizing: Option<ReferenceResizeDrag>,
    reference_resize_hover: bool,
    toc_collapsed: HashSet<usize>,
    folder_root: Option<PathBuf>,
    workspace_drafts: Vec<workspace::DraftLayout>,
    folder_entries: Vec<FolderEntry>,
    folder_scan: Option<std::sync::Arc<()>>,
    pending_open: Option<std::sync::Arc<Instant>>,
    folder_visible: usize,
    collapsed_folders: HashSet<PathBuf>,
    recent_paths: Vec<PathBuf>,
    overlay: OverlayKind,
    wb_focus: FocusHandle,
    modal_focus: FocusHandle,
    modal_end: FocusHandle,
    modal_was_open: bool,
    popup_was_open: bool,
    modal_was_palette: bool,
    modal_was_settings: bool,
    cached_custom_themes: Vec<(String, String, Palette)>,
    cached_custom_themes_dark: Option<bool>,
    force_quit_confirmed: bool,
    save_prompt_open: bool,
    export_inputs_dirty: bool,
    last_theme: Option<(String, bool, u8, String, String)>,
    cmd_palette_selected: usize,
    cmd_palette_scroll: gpui_kit::UniformListScrollHandle,
    cmd_palette_count: Cell<usize>,
    ws_switcher_selected: usize,
    ws_switcher_scroll: ScrollHandle,
    zen_mode: bool,
    zen_exit_hover: bool,
    toast: Option<(FeedbackTone, String, std::mem::Discriminant<OverlayKind>)>,
    toast_seq: u64,
    find: FindState,
    export: ExportDialogState,
    recording_shortcut_id: Option<String>,
    shortcut_notice: Option<(FeedbackTone, String)>,
    open_font_picker: Option<usize>,
    dirty_since: Option<Instant>,
    last_checkpoint_at: Instant,
    auto_save_first_dirty: Option<Instant>,
    auto_save_last_edit: Option<Instant>,
    recovery: Option<RecoveryCoordinator>,
    image_cache: RemoteImageCache,
    install_kind: InstallKind,
    update_state: UpdateState,
    update_scroll: ScrollHandle,
    // Inputs & scroll handles
    find_query_input: Entity<InputState>,
    find_replace_input: Entity<InputState>,
    cmd_palette_input: Entity<InputState>,
    ws_switcher_input: Entity<InputState>,
    exp_title_input: Entity<InputState>,
    exp_subtitle_input: Entity<InputState>,
    exp_author_input: Entity<InputState>,
    exp_date_input: Entity<InputState>,
    exp_margin_input: Entity<InputState>,
    exp_document_id_input: Entity<InputState>,
    font_search_input: Entity<InputState>,
    set_assets_input: Entity<InputState>,
    image_drops: image_drop::ImageDrops,
    link_input: Entity<InputState>,
    link_input_needs_focus: bool,
    code_lang_input: Entity<InputState>,
    code_lang_input_needs_focus: bool,
    code_lang_selected: usize,
    code_lang_scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,
    toc_scroll: ScrollHandle,
    tab_scroll: ScrollHandle,
    popup_menu: Rc<crate::desktop::ui::menu::MenuNavigation>,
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
        let (mut prefs, prefs_error) = if preview {
            (Preferences::default(), None)
        } else {
            match read_preferences(&app_data_dir) {
                Ok(prefs) => (prefs, None),
                Err(error) => (Preferences::default(), Some(error)),
            }
        };
        let prefs_at_last_save = prefs.clone();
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
        let exp_margin_input = cx.new(|cx| InputState::new(window, cx).placeholder("2cm 2.4cm"));
        let exp_document_id_input = cx.new(|cx| InputState::new(window, cx));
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
        let code_lang_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if prefs.language.is_english() {
                "Search or type language…"
            } else {
                "搜索或输入语言…"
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
        let sidebar_open = prefs.sidebar_open;
        let toc_pinned = prefs.toc_pinned.unwrap_or(toc_auto_open);
        let wb_focus = cx.focus_handle();
        let initial_theme_key = (
            prefs.theme_family.clone(),
            palette.dark,
            prefs.ui_scale,
            prefs.ui_font.clone(),
            prefs.code_font.clone(),
        );
        let mut wb = Self {
            tools: Default::default(),
            knowledge: Default::default(),
            publish: Default::default(),
            image_tools: Default::default(),
            writing: Default::default(),
            revisions: Default::default(),
            preview,
            app_data_dir: app_data_dir.clone(),
            prefs_at_last_save,
            prefs_error,
            prefs,
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
            hovered_tab: None,
            sidebar_open,
            sidebar_recent_expanded: false,
            sidebar_resizing: None,
            sidebar_resize_hover: false,
            toc_pinned,
            toc_narrow_open: false,
            was_wide_canvas: false,
            toc_hover: false,
            toc_resizing: None,
            toc_resize_hover: false,
            reference_resizing: None,
            reference_resize_hover: false,
            toc_collapsed: HashSet::new(),
            folder_root: None,
            workspace_drafts: Vec::new(),
            folder_entries: Vec::new(),
            folder_scan: None,
            pending_open: None,
            folder_visible: FOLDER_PAGE,
            collapsed_folders: HashSet::new(),
            recent_paths: Vec::new(),
            overlay: OverlayKind::None,
            wb_focus,
            modal_focus: cx.focus_handle(),
            modal_end: cx.focus_handle(),
            modal_was_open: false,
            popup_was_open: false,
            modal_was_palette: false,
            modal_was_settings: false,
            cached_custom_themes: Vec::new(),
            cached_custom_themes_dark: None,
            force_quit_confirmed: false,
            save_prompt_open: false,
            export_inputs_dirty: false,
            last_theme: Some(initial_theme_key),
            cmd_palette_selected: 0,
            cmd_palette_scroll: gpui_kit::UniformListScrollHandle::new(),
            cmd_palette_count: Cell::new(0),
            ws_switcher_selected: 0,
            ws_switcher_scroll: ScrollHandle::new(),
            zen_mode: false,
            zen_exit_hover: false,
            toast: None,
            toast_seq: 0,
            find: FindState::default(),
            export: ExportDialogState::default(),
            recording_shortcut_id: None,
            shortcut_notice: None,
            open_font_picker: None,
            dirty_since: None,
            last_checkpoint_at: Instant::now(),
            auto_save_first_dirty: None,
            auto_save_last_edit: None,
            recovery,
            image_cache,
            install_kind,
            update_state: UpdateState::Idle,
            update_scroll: ScrollHandle::new(),
            find_query_input,
            find_replace_input,
            cmd_palette_input,
            ws_switcher_input,
            exp_title_input,
            exp_subtitle_input,
            exp_author_input,
            exp_date_input,
            exp_margin_input,
            exp_document_id_input,
            font_search_input,
            set_assets_input,
            image_drops: Default::default(),
            link_input,
            link_input_needs_focus: false,
            code_lang_input,
            code_lang_input_needs_focus: false,
            code_lang_selected: 0,
            code_lang_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            toc_scroll: ScrollHandle::new(),
            tab_scroll: ScrollHandle::new(),
            popup_menu: Rc::default(),
            last_tab_bar_width: 0.0,
            settings_scroll: ScrollHandle::new(),
            font_picker_scroll: ScrollHandle::new(),
            localized_subs: Vec::new(),
            _subs: subs,
        };
        wb.localized_subs = wb.subscribe_localized_inputs(cx);
        crate::export::typst::runner::set_custom_typst_bin_path(Some(&wb.prefs.typst_bin_path));
        wb.refresh_typst_status(cx);

        // Restore recovery journal if not in preview mode
        let mut restored_dirty = false;
        let mut missing_clean_files = 0usize;
        if let Some(journal) = previous_session {
            wb.recent_paths = journal.recent_paths;
            wb.tools.closed = journal
                .closed_tabs
                .into_iter()
                .filter(|entry| entry.path.is_file())
                .take(24)
                .map(tabs::ClosedTab::from_entry)
                .collect();
            if let Some(folder) = journal.folder_root
                && folder.is_dir()
            {
                let normalized = normalize_workspace_path(&folder);
                wb.folder_root = Some(normalized.clone());
                wb.refresh_folder(cx);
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
                    tab.is_initial_welcome =
                        rdoc.initial_welcome && tab.path.is_none() && !rdoc.dirty;
                    if rdoc.pinned {
                        wb.tools.pinned.insert(tab.id);
                    }
                    if tab.recovered
                        && let Some(recovery) = &mut wb.recovery
                    {
                        recovery
                            .note_restored(tab.id, tab.writer.read(cx).editor.document.revision());
                    }
                    tab.writer.update(cx, |v, cx| {
                        v.draft_assets = rdoc.draft_assets;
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
            // A second window's recovered drafts may include pinned tabs.
            wb.place_pinned_tabs_first();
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
                    content: Self::welcome_content(&wb.prefs),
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
                "Recovered drafts. Review and save them manually."
            } else {
                "已找回未保存的草稿。请核对内容后手动保存。"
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

        wb.apply_prefs_to_tabs(cx);
        wb.focus_tab(wb.active_tab, window, cx);

        // Hidden tabs stop rendering, so check the active writer's live focus on each tick.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(530))
                    .await;
                let Ok(true) = cx.update(|window, cx| {
                    let Some(workbench) = this.upgrade() else {
                        return false;
                    };
                    if window.is_window_active() {
                        let wb = workbench.read(cx);
                        if let Some(tab) = wb.tabs.get(wb.active_tab) {
                            let writer = tab.writer.clone();
                            writer.update(cx, |writer, _| writer.blink_caret(window));
                        }
                    }
                    true
                }) else {
                    break;
                };
            }
        })
        .detach();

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
                        wb.observe_counts(false, cx);
                        wb.maybe_auto_save(cx);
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
            let last_check = wb
                .prefs
                .last_update_check_epoch
                .max(wb.prefs.last_update_attempt_epoch);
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
                    } else if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.replace_current_match(cx);
                    }
                },
            ),
            cx.subscribe(&self.cmd_palette_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.cmd_palette_selected = 0;
                    this.cmd_palette_scroll
                        .scroll_to_item(0, gpui_kit::ScrollStrategy::Center);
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
            cx.subscribe(&self.code_lang_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.reset_code_language_selection(cx);
                    cx.notify();
                }
            }),
        ]
    }

    fn rebuild_localized_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.knowledge.reset_dock_inputs();
        let lang = self.prefs.language;
        let fq_val = self.find_query_input.read(cx).value().to_string();
        let fr_val = self.find_replace_input.read(cx).value().to_string();
        let cp_val = self.cmd_palette_input.read(cx).value().to_string();
        let ws_val = self.ws_switcher_input.read(cx).value().to_string();
        let fs_val = self.font_search_input.read(cx).value().to_string();
        let cl_val = self.code_lang_input.read(cx).value().to_string();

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
        self.code_lang_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(cl_val)
                .placeholder(if lang.is_english() {
                    "Search or type language…"
                } else {
                    "搜索或输入语言…"
                })
        });
        self.localized_subs = self.subscribe_localized_inputs(cx);
    }

    fn welcome_content(prefs: &Preferences) -> String {
        let sample = if prefs.language.is_english() {
            WELCOME_SAMPLE_EN
        } else {
            WELCOME_SAMPLE_ZH
        };
        // include_str! preserves CRLF on Windows. The editor uses LF internally.
        let sample = sample.replace("\r\n", "\n");
        let mut out = String::with_capacity(sample.len());
        for (i, part) in sample.split('`').enumerate() {
            if i > 0 {
                out.push('`');
            }
            let binding = match part {
                "Ctrl+N" => prefs.effective_shortcut("new_doc"),
                "Ctrl+O" => prefs.effective_shortcut("open_doc"),
                "Ctrl+S" => prefs.effective_shortcut("save_doc"),
                "Ctrl+Shift+O" => prefs.effective_shortcut("open_folder"),
                "Ctrl+Shift+F" => Some("ctrl-shift-f"),
                "Ctrl+Shift+P" => prefs.effective_shortcut("export_typst"),
                "Ctrl+Shift+M" => prefs.effective_shortcut("toggle_source"),
                "Ctrl+P" => prefs.effective_shortcut("command_palette"),
                "Ctrl+Alt+O" => prefs.effective_shortcut("switch_workspace"),
                "Ctrl+\\" => prefs.effective_shortcut("toggle_sidebar"),
                "Ctrl+F" => prefs.effective_shortcut("find_replace"),
                "Ctrl+H" => prefs.effective_shortcut("open_replace"),
                "F8" => prefs.effective_shortcut("paragraph_focus"),
                "F9" => prefs.effective_shortcut("typewriter"),
                "Ctrl+Shift+L" => Some("ctrl-shift-l"),
                "Alt+T" => Some("alt-t"),
                _ => None,
            };
            if let Some(raw) = binding {
                out.push_str(&format_shortcut_display(raw));
            } else {
                out.push_str(part);
            }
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
        self.knowledge.invalidate_dock();
        self.pending_open = None;
        self.toc_collapsed.clear();
        // Only the writer that owned the previous results can have highlights.
        if let Some((id, _, _)) = self.find.match_version
            && let Some(tab) = self.tabs.iter().find(|tab| tab.id == id)
        {
            tab.writer.update(cx, |v, cx| v.clear_search_highlights(cx));
        }
        if self.find.scope.take().is_some() {
            self.find.open = false;
        }
        if self.find.open {
            self.refresh_find_matches(cx);
        } else {
            self.find.clear_results();
        }
    }

    fn switch_to_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        // Re-selecting the current tab also supersedes a pending file click.
        self.pending_open = None;
        if self.active_tab != idx {
            self.remember_location(cx);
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
                    pinned: self.tools.pinned.contains(&tab.id),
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

    fn open_general_settings(&mut self) {
        self.sync_export_templates();
        self.settings_scroll.set_offset(point(px(0.), px(0.)));
        self.open_font_picker = None;
        self.overlay = OverlayKind::Settings(SettingsTab::General);
    }

    fn sync_export_templates(&mut self) {
        let custom = (!self.preview).then(|| user_templates_dir(&self.app_data_dir));
        (self.export.templates, self.export.template_issues) =
            scan_templates(custom.as_deref(), self.prefs.language.is_english());
        self.export
            .template_id
            .clone_from(&self.prefs.default_typst_template);
        self.export.template_path = self
            .export
            .templates
            .iter()
            .find(|t| t.id == self.export.template_id)
            .and_then(|t| t.source_path.clone());
    }

    fn persist_prefs(&mut self) {
        if self.preview || self.prefs == self.prefs_at_last_save {
            return;
        }
        match save_preference_changes(&self.app_data_dir, &self.prefs_at_last_save, &self.prefs) {
            Ok(()) => {
                self.prefs_at_last_save.clone_from(&self.prefs);
                self.prefs_error = None;
            }
            Err(error) => self.prefs_error = Some(error),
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

    pub(super) fn toggle_status_bar_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.show_status_bar = !self.prefs.show_status_bar;
        self.persist_prefs();
        cx.notify();
    }

    pub(super) fn toggle_hide_syntax_markers_pref(&mut self, cx: &mut App) {
        self.prefs.hide_syntax_markers = !self.prefs.hide_syntax_markers;
        self.persist_prefs();
        self.apply_prefs_to_tabs(cx);
    }

    pub(super) fn set_code_wrap_pref(&mut self, wrap: bool, cx: &mut App) {
        if self.prefs.code_wrap == wrap {
            return;
        }
        self.prefs.code_wrap = wrap;
        self.persist_prefs();
        self.apply_prefs_to_tabs(cx);
    }

    pub(super) fn toggle_zen_mode(&mut self, cx: &mut Context<Self>) {
        self.zen_mode = !self.zen_mode;
        self.zen_exit_hover = false;
        self.toc_hover = false;
        self.toc_narrow_open = false;
        self.sidebar_resizing = None;
        self.toc_resizing = None;
        if self.zen_mode {
            let msg = if self.prefs.language.is_english() {
                "Zen Mode · Press F11 or hover top-right to exit"
            } else {
                "已进入专注模式 · 按 F11 或移至右上角退出"
            };
            self.show_toast(FeedbackTone::Info, msg, cx);
        }
        cx.notify();
    }

    pub(super) fn fold_all_sections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            tab.writer.update(cx, |v, cx| v.fold_all(window, cx));
        }
    }

    pub(super) fn unfold_all_sections(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            tab.writer.update(cx, |v, cx| v.unfold_all(window, cx));
        }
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
                if v.code_wrap != self.prefs.code_wrap {
                    v.prose_layout.borrow_mut().measured_heights.clear();
                }
                v.code_wrap = self.prefs.code_wrap;
                if v.hide_syntax_markers != self.prefs.hide_syntax_markers {
                    v.prose_layout.borrow_mut().measured_heights.clear();
                }
                v.hide_syntax_markers = self.prefs.hide_syntax_markers;
                v.table_auto_width = self.prefs.table_auto_width;
                v.auto_pairs = self.prefs.auto_pairs;
                v.smart_paste = self.prefs.smart_paste;
                v.tab_size = self.prefs.tab_size;
                v.paragraph_focus = self.prefs.paragraph_focus;
                v.typewriter = self.prefs.typewriter;
                v.column = self.prefs.column_tier.width_px();
                v.load_remote_images = self.prefs.allow_remote_images;
                v.set_english(english);
                cx.notify();
            });
        }
        if let Some(reference) = &self.tools.reference {
            reference.writer.update(cx, |v, cx| {
                if v.code_wrap != self.prefs.code_wrap {
                    v.prose_layout.borrow_mut().measured_heights.clear();
                }
                v.code_wrap = self.prefs.code_wrap;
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
        self.push_prepared_tab(PreparedTab::new(args), window, cx);
    }

    fn push_prepared_tab(&mut self, tab: PreparedTab, window: &mut Window, cx: &mut Context<Self>) {
        let PreparedTab {
            title,
            path,
            file,
            saved,
            document,
            mode,
            recovered,
        } = tab;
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
        let pal = self.current_palette(window);
        let id = self.next_tab_id;
        self.next_tab_id += 1;

        let input_blocked = Self::is_blocking_overlay(&self.overlay);
        let prose_font = resolve_prose_font(&self.prefs.prose_font, cx);
        let code_font = resolve_code_font(&self.prefs.code_font, cx);
        let prose_preset = ProseFontPreset::from_pref(&self.prefs.prose_font);
        let english = self.prefs.language.is_english();
        let allow_remote = self.prefs.allow_remote_images;
        let draft_images_dir = self.draft_images_dir();
        let base_dir = path
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .or_else(|| Some(draft_images_dir.clone()));
        let img_cache = self.image_cache.clone();
        let writer = cx.new(|cx| {
            let mut v = Writer::from_document(document, pal, cx);
            v.base_dir = base_dir;
            v.draft_images_dir = Some(draft_images_dir);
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
            v.code_wrap = self.prefs.code_wrap;
            v.hide_syntax_markers = self.prefs.hide_syntax_markers;
            v.table_auto_width = self.prefs.table_auto_width;
            v.auto_pairs = self.prefs.auto_pairs;
            v.smart_paste = self.prefs.smart_paste;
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
                    if let Some(tab) = this.tabs.iter_mut().find(|tab| tab.id == id)
                        && let Some(guard) = &mut tab.restore_guard
                    {
                        guard.observe(&tab.writer.read(cx).editor.document);
                    }
                    this.writing.counts.changed(id);
                    let now = Instant::now();
                    this.dirty_since.get_or_insert(now);
                    this.auto_save_first_dirty.get_or_insert(now);
                    this.auto_save_last_edit = Some(now);
                    // Navigation also emits Text. Reuse the existing search
                    // results unless the document, tab or canvas changed.
                    if this.find.open && this.matches_are_current(cx) {
                        this.refresh_find_selection(false, cx);
                    }
                    cx.notify();
                }
                Changed::Selection => {
                    this.sync_reference_scroll(cx);
                    cx.notify();
                }
                Changed::Code { node_pos, anchor } => {
                    this.open_code_language_picker(tab_writer_id, *node_pos, *anchor, window, cx);
                }
                Changed::SetCodeWrap(wrap) => {
                    this.set_code_wrap_pref(*wrap, cx);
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
                    this.insert_image_files(
                        image_drop::FileOrigin::Clipboard,
                        paths.clone(),
                        tab_writer_id,
                        window,
                        cx,
                    );
                }
                Changed::PickImage => {
                    this.prompt_insert_image(tab_writer_id, window, cx);
                }
                Changed::EditImage(pos) => {
                    this.open_image_properties(tab_writer_id, *pos, window, cx);
                }
                Changed::Lightbox(content) => {
                    this.image_tools.reset_lightbox();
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

        let writer_load_error = writer.read(cx).prose.load_error().map(str::to_owned);
        self.writing.counts.start(id, writer.read(cx));
        self.tabs.push(TabState {
            id,
            title,
            path,
            file,
            saved,
            conflict: false,
            recovered,
            restore_guard: None,
            is_initial_welcome: false,
            last_auto_history_at: None,
            writer,
            _sub: sub,
        });
        self.active_tab = self.tabs.len() - 1;
        self.tab_scroll.scroll_to_item(self.active_tab);
        self.on_active_tab_changed(cx);
        self.sync_wiki_targets_to_tabs(cx);
        if let Some(err) = writer_load_error {
            let msg = if self.prefs.language.is_english() {
                format!("Opened in Source Mode: {err}")
            } else {
                format!("文档已以源码模式打开：{err}")
            };
            self.show_toast(FeedbackTone::Warning, msg, cx);
        }
    }

    pub(super) fn sync_wiki_targets_to_tabs(&self, cx: &mut App) {
        use std::collections::{HashMap, HashSet};
        let is_md = |p: &Path| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "md" | "mdx" | "markdown" | "txt"
                )
            })
        };
        let mut seen = HashSet::new();
        let mut paths = Vec::new();
        for entry in &self.folder_entries {
            if !entry.is_dir && is_md(&entry.path) {
                let k = crate::preferences::workspace_path_key(&entry.path);
                if seen.insert(k) {
                    paths.push(entry.path.clone());
                }
            }
        }
        for tab in &self.tabs {
            if let Some(p) = &tab.path
                && is_md(p)
            {
                let k = crate::preferences::workspace_path_key(p);
                if seen.insert(k) {
                    paths.push(p.clone());
                }
            }
        }
        let mut stem_counts: HashMap<String, usize> = HashMap::new();
        for p in &paths {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                *stem_counts.entry(stem.to_ascii_lowercase()).or_default() += 1;
            }
        }
        let mut targets: Vec<(String, String)> = paths
            .into_iter()
            .filter_map(|p| {
                let stem = p.file_stem().and_then(|s| s.to_str())?.to_owned();
                let rel_hint = self
                    .folder_root
                    .as_deref()
                    .and_then(|root| p.strip_prefix(root).ok())
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&stem)
                            .to_owned()
                    });
                let unique = stem_counts
                    .get(&stem.to_ascii_lowercase())
                    .is_some_and(|&c| c == 1);
                let target = if unique {
                    stem
                } else {
                    let p_no_ext = p.with_extension("");
                    self.folder_root
                        .as_deref()
                        .and_then(|root| p_no_ext.strip_prefix(root).ok())
                        .map(|r| r.to_string_lossy().replace('\\', "/"))
                        .unwrap_or(rel_hint.clone())
                };
                Some((target, rel_hint))
            })
            .collect();
        targets.sort_by(|a, b| {
            a.0.to_ascii_lowercase()
                .cmp(&b.0.to_ascii_lowercase())
                .then_with(|| a.1.cmp(&b.1))
        });
        let targets = std::sync::Arc::new(targets);
        for tab in &self.tabs {
            tab.writer.update(cx, |w, _| {
                w.wiki_targets = targets.clone();
            });
        }
    }

    fn draft_images_dir(&self) -> PathBuf {
        if self.preview {
            std::env::temp_dir().join("marktype-preview-images")
        } else {
            crate::storage::recovery_assets_dir(&self.app_data_dir)
        }
    }

    fn save_image_payload_for_tab(
        &self,
        doc_path: Option<&Path>,
        bytes: &[u8],
        format: MediaFormat,
    ) -> Result<String, StorageError> {
        let base = doc_path
            .and_then(Path::parent)
            .map(Path::to_owned)
            .unwrap_or_else(|| self.draft_images_dir());
        let (_, rel) = save_image_in(&base, &self.prefs.assets_subdir, bytes, format.ext())?;
        Ok(rel)
    }

    fn save_pasted_image_locally(
        &mut self,
        payload: &ImagePayload,
        writer_id: gpui_kit::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pos) = self
            .tabs
            .iter()
            .position(|t| t.writer.entity_id() == writer_id)
        else {
            return false;
        };
        let doc_path = self.tabs[pos].path.clone();
        match self.save_image_payload_for_tab(doc_path.as_deref(), &payload.bytes, payload.format) {
            Ok(rel) => {
                let url = crate::export::encode_url_path(&rel);
                let alt = if payload.alt.is_empty() {
                    "image"
                } else {
                    payload.alt.as_str()
                };
                let inserted = self.tabs[pos].writer.update(cx, |v, cx| {
                    if !v.insert_image_markdown(alt, &url, window, cx) {
                        return false;
                    }
                    if doc_path.is_none() {
                        v.draft_assets.push(rel);
                    }
                    true
                });
                if !inserted {
                    let msg = if self.prefs.language.is_english() {
                        "Image saved, but it could not be inserted here."
                    } else {
                        "图片已保存，但当前选区无法插入图片。"
                    };
                    self.show_toast(FeedbackTone::Error, msg, cx);
                }
                inserted
            }
            Err(err) => {
                self.show_toast(FeedbackTone::Error, err.to_string(), cx);
                false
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
                            wb.insert_image_files(
                                image_drop::FileOrigin::Picker,
                                imgs,
                                writer_id,
                                window,
                                cx,
                            );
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
        if self.follow_workspace_link(trimmed, writer_id, window, cx) {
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
        if let Some(file_path) = resolve_link_path(candidate) {
            if file_path.is_dir() {
                cx.open_with_system(&system_open_path(&file_path));
                return;
            }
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

    fn record_recent(&mut self, path: &Path, cx: &App) {
        self.recent_paths.retain(|p| !Self::same_file_path(p, path));
        self.insert_recent(path, cx);
    }

    fn insert_recent(&mut self, path: &Path, cx: &App) {
        self.pending_open = None;
        self.recent_paths.insert(0, path.to_path_buf());
        if self.recent_paths.len() > 20 {
            self.recent_paths.truncate(20);
        }
        if !self.preview {
            super::sync_windows_jumplist(&self.recent_paths, cx);
        }
    }

    fn set_sidebar_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.sidebar_open = open;
        self.tools.sidebar_priority = open && self.tools.reference.is_some();
        self.sidebar_resizing = None;
        self.sidebar_resize_hover = false;
        self.prefs.sidebar_open = open;
        self.persist_prefs();
        cx.notify();
    }

    fn remove_recent_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let before = self.recent_paths.len();
        self.recent_paths.retain(|p| !Self::same_file_path(p, path));
        if self.recent_paths.len() != before {
            if !self.preview {
                super::sync_windows_jumplist(&self.recent_paths, cx);
            }
            self.dirty_since = Some(Instant::now());
            cx.notify();
        }
    }

    fn clear_recent_paths(&mut self, cx: &mut Context<Self>) {
        if self.recent_paths.is_empty() {
            return;
        }
        self.recent_paths.clear();
        if !self.preview {
            super::sync_windows_jumplist(&self.recent_paths, cx);
        }
        self.dirty_since = Some(Instant::now());
        cx.notify();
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
                    self.open_workspace_folder(p, cx);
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

    fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prefs.multi_tab
            && !self.is_pinned(self.active_tab)
            && self
                .tabs
                .get(self.active_tab)
                .is_some_and(|t| !t.is_dirty(cx))
        {
            self.remember_closed_tab(self.active_tab, cx);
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
        self.pending_open = None;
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
            if let Ok(Ok(Some(mut paths))) = rx.await {
                let _ = cx.update(|window, cx| {
                    ent.update(cx, |wb, cx| {
                        if paths.len() == 1 {
                            wb.open_selected_file(paths.remove(0), window, cx);
                            return;
                        }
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
                    self.writing.counts.start(t.id, t.writer.read(cx));
                    t.saved = SavedText::new(loaded.text);
                    t.conflict = false;
                    t.recovered = false;
                    t.restore_guard = None;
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
        if self.is_pinned(idx) {
            self.overlay = OverlayKind::None;
            self.show_toast(
                FeedbackTone::Info,
                self.tool_text("请先取消固定此标签", "Unpin this tab before closing it"),
                cx,
            );
            return;
        }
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
        self.pending_open = None;
        let was_active = idx == self.active_tab;
        self.remember_closed_tab(idx, cx);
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
        self.pending_open = None;
        let prev_active_id = self.tabs.get(self.active_tab).map(|t| t.id);
        let mut skipped_dirty = 0usize;
        for i in (0..self.tabs.len()).rev() {
            if self.is_pinned(i) || !predicate(i, &self.tabs[i], cx) {
                continue;
            }
            if self.tabs[i].is_dirty(cx) {
                skipped_dirty += 1;
                continue;
            }
            self.remember_closed_tab(i, cx);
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
        self.create_new_file_in_dir(&root, window, cx);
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
                    pinned: self.tools.pinned.contains(&tab.id),
                    initial_welcome: tab.is_initial_welcome && !dirty,
                    line_ending_crlf: c.is_crlf(),
                    cursor_byte: c.editor.document.selection().head,
                    cursor_prose: c.uses_prose_canvas().then(|| c.prose.selection().head()),
                    draft_assets: c.draft_assets.clone(),
                    scroll_y_bits: c.scroll_offset_y().to_bits(),
                    view_mode: mode.into(),
                }
            })
            .collect();

        let closed_tabs = self
            .tools
            .closed
            .iter()
            .map(tabs::ClosedTab::to_entry)
            .collect();

        RecoveryJournal {
            version: crate::session::SESSION_VERSION,
            generation: 0,
            active_tab: self.active_tab,
            folder_root: self.folder_root.clone(),
            recent_paths: self.recent_paths.clone(),
            closed_tabs,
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

    fn show_exit_confirm(&mut self, cx: &mut Context<Self>) {
        // Cancelling exit returns to the editor. Retire the export sheets now
        // so their asynchronous jobs cannot restore hidden state or steal focus.
        self.close_pdf_preview(cx);
        self.close_gallery(cx);
        self.overlay = OverlayKind::ExitConfirm;
        cx.notify();
    }

    fn checkpoint_before_exit(&mut self, cx: &mut Context<Self>) -> bool {
        self.observe_counts(true, cx);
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
                self.show_exit_confirm(cx);
            }
            self.recovery_error(&err, cx);
            return false;
        }
        true
    }

    fn discard_and_quit(&mut self, cx: &mut Context<Self>) {
        self.observe_counts(true, cx);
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
        if self.knowledge.is_committing() {
            return false;
        }
        let wb_bounds = window.window_bounds();
        let b = wb_bounds.get_bounds();
        self.prefs.window_maximized = window.is_maximized();
        self.prefs.window_x = Some(f32::from(b.origin.x));
        self.prefs.window_y = Some(f32::from(b.origin.y));
        self.prefs.window_width = f32::from(b.size.width).clamp(800.0, 2400.0);
        self.prefs.window_height = f32::from(b.size.height).clamp(560.0, 1600.0);
        self.prefs.sidebar_open = self.sidebar_open;
        self.prefs.toc_pinned = Some(self.toc_pinned);
        self.snapshot_current_workspace_tabs();
        let already_warned = self.prefs_error.is_some();
        self.persist_prefs();

        if self.force_quit_confirmed {
            return true;
        }
        if !already_warned && self.prefs_error.is_some() {
            cx.notify();
            return false;
        }
        if self.save_prompt_open || self.guard_pending_images(PendingImageAction::Quit, cx) {
            return false;
        }
        let dirty_count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
        if dirty_count == 0 {
            self.checkpoint_before_exit(cx)
        } else {
            self.show_exit_confirm(cx);
            false
        }
    }

    pub fn request_quit(&mut self, cx: &mut Context<Self>) {
        if self.knowledge.is_committing() {
            return;
        }
        if self.save_prompt_open || self.guard_pending_images(PendingImageAction::Quit, cx) {
            return;
        }
        let dirty_count = self.tabs.iter().filter(|t| t.is_dirty(cx)).count();
        if dirty_count == 0 {
            self.quit_with_session(cx);
        } else {
            self.show_exit_confirm(cx);
        }
    }

    fn show_toast(&mut self, tone: FeedbackTone, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        self.toast = Some((tone, msg.into(), std::mem::discriminant(&self.overlay)));
        let ent = cx.entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            cx.update(|cx| {
                ent.update(cx, |wb, cx| {
                    if wb.toast_seq == seq {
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

        if !self.preview {
            let now = now_epoch_secs();
            match reserve_update_check(&self.app_data_dir, manual, now) {
                Ok(false) => return,
                Ok(true) => {
                    self.prefs.last_update_attempt_epoch = now;
                    self.prefs_at_last_save.last_update_attempt_epoch = now;
                }
                Err(error) => {
                    self.prefs_error = Some(error);
                    cx.notify();
                    if !manual {
                        return;
                    }
                }
            }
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
        if self.knowledge.is_committing() {
            return;
        }
        let UpdateState::ReadyToInstall(staged) = self.update_state.clone() else {
            return;
        };
        if save_dirty_first {
            self.save_dirty_tabs(AfterSave::Update, window, cx);
            return;
        }
        if self.guard_pending_images(PendingImageAction::Update, cx) {
            return;
        }

        let wb_bounds = window.window_bounds();
        let b = wb_bounds.get_bounds();
        self.prefs.window_maximized = window.is_maximized();
        self.prefs.window_x = Some(f32::from(b.origin.x));
        self.prefs.window_y = Some(f32::from(b.origin.y));
        self.prefs.window_width = f32::from(b.size.width).clamp(800.0, 2400.0);
        self.prefs.window_height = f32::from(b.size.height).clamp(560.0, 1600.0);
        self.prefs.sidebar_open = self.sidebar_open;
        self.prefs.toc_pinned = Some(self.toc_pinned);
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
            .width(560.0)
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

        let notes_max_h = (vp_h - 320.0).clamp(140.0, 280.0);
        let render_notes_box = |rel: &ReleaseInfo| {
            let content: AnyElement = if rel.notes.is_empty() {
                div()
                    .text_size(px(13.0))
                    .line_height(px(19.5))
                    .text_color(Palette::hsla(pal.muted))
                    .child(tr(lang, "update.no_notes"))
                    .into_any_element()
            } else {
                crate::desktop::release_notes::render_release_notes_markdown(
                    "upd-note", &rel.notes, pal,
                )
                .into_any_element()
            };
            let list = div()
                .id("update-notes-scroll")
                .w_full()
                .max_h(px(notes_max_h))
                .overflow_y_scroll()
                .track_scroll(&self.update_scroll)
                .px(px(14.0))
                .py(px(11.0))
                .rounded(px(RADIUS_LG))
                .bg(Palette::hsla(pal.surface))
                .border_1()
                .border_color(pal.hairline_border())
                .child(content);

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

    // ---- Export ----

    pub(super) fn refresh_typst_status(&mut self, cx: &mut Context<Self>) {
        let custom_path = self.prefs.typst_bin_path.trim().to_owned();
        crate::export::typst::runner::set_custom_typst_bin_path(Some(&custom_path));
        self.export.typst_status = crate::export::typst::runner::TypstAvailability::Checking;
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async move {
                    crate::export::typst::runner::detect_typst_with_override(
                        (!custom_path.is_empty()).then_some(custom_path.as_str()),
                    )
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.export.typst_status = status;
                cx.notify();
            });
        })
        .detach();
    }

    fn browse_typst_binary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = tr(self.prefs.language, "export.typst_browse");
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        let ent = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(path) = paths.pop()
                && path.is_file()
            {
                let _ = cx.update(|_, cx| {
                    ent.update(cx, |wb, cx| {
                        wb.prefs.typst_bin_path = path.to_string_lossy().into_owned();
                        wb.persist_prefs();
                        wb.refresh_typst_status(cx);
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    fn restore_default_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prev_lang = self.prefs.language;
        let prev_workspaces = self.prefs.recent_workspaces.clone();
        let prev_s3 = self.prefs.s3.clone();
        let prev_snippets = self.prefs.snippets.clone();
        let prev_typst_bin = self.prefs.typst_bin_path.clone();
        self.prefs = Preferences::default();
        self.prefs.recent_workspaces = prev_workspaces;
        self.prefs.s3 = prev_s3;
        self.prefs.snippets = prev_snippets;
        self.prefs.typst_bin_path = prev_typst_bin;
        crate::i18n::set_language(self.prefs.language);
        if self.prefs.language != prev_lang {
            self.rebuild_localized_inputs(window, cx);
        }
        let assets_dir = self.prefs.assets_subdir.clone();
        self.set_assets_input
            .update(cx, |i, cx| i.set_value(assets_dir, window, cx));
        super::apply_custom_shortcuts(&self.prefs.shortcuts, cx);
        self.apply_prefs_to_tabs(cx);
        self.toc_pinned = self.prefs.toc_auto_open;
        self.toc_resizing = None;
        self.toc_resize_hover = false;
        self.sidebar_resizing = None;
        self.sidebar_resize_hover = false;
        self.persist_prefs();
        self.sync_theme(window, cx);
        self.sync_export_templates();
        self.overlay = OverlayKind::Settings(SettingsTab::General);
        let msg = if self.prefs.language.is_english() {
            "Settings restored to defaults"
        } else {
            "已恢复默认设置"
        };
        self.show_toast(FeedbackTone::Success, msg, cx);
        cx.notify();
    }

    fn open_export_dialog(&mut self, fmt: ExportFormat, cx: &mut Context<Self>) {
        self.prepare_export(fmt, None, cx);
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
        let margin = match &m.margin {
            Some(crate::export::typst::frontmatter::PageMargin::Uniform(value)) => value.clone(),
            _ => String::new(),
        };
        self.exp_margin_input
            .update(cx, |i, cx| i.set_value(margin, window, cx));
        self.exp_document_id_input.update(cx, |i, cx| {
            i.set_value(m.layout.document_id.clone(), window, cx)
        });
    }

    fn read_export_inputs(&mut self, cx: &mut Context<Self>) -> bool {
        if self.export.format == ExportFormat::TypstPdf && self.export.selected_template().is_none()
        {
            cx.notify();
            return false;
        }
        let margin = self.exp_margin_input.read(cx).value();
        let valid = self.export.validate_form(&margin, self.prefs.language);
        // A successful retry clears the error even if the save prompt is cancelled.
        cx.notify();
        if !valid {
            return false;
        }
        let meta = &mut self.export.metadata;
        meta.title = self.exp_title_input.read(cx).value().to_string();
        meta.subtitle = self.exp_subtitle_input.read(cx).value().to_string();
        meta.author = self.exp_author_input.read(cx).value().to_string();
        meta.date = self.exp_date_input.read(cx).value().to_string();
        if self.export.format == ExportFormat::TypstPdf {
            meta.layout.document_id = self
                .exp_document_id_input
                .read(cx)
                .value()
                .trim()
                .to_string();
        }
        true
    }

    fn resolve_html_export_palette(&self, window: &Window) -> Palette {
        let editor_palette = self.current_palette(window);
        if let Some(id) = self.export.html_theme_id.as_deref()
            && let Some(family) = THEME_FAMILIES.iter().find(|f| f.id == id)
        {
            if self.export.html_light_print || !editor_palette.dark {
                family.light
            } else {
                family.dark
            }
        } else {
            editor_palette
        }
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn build_html_export_options<'a>(
        title: &'a str,
        palette: Palette,
        light_print: bool,
        show_toc: bool,
        english: bool,
        base_dir: Option<&'a Path>,
        inline_local_images: bool,
        highlight_code: Option<&'a dyn Fn(&str, &str) -> String>,
        render_mermaid: Option<&'a dyn Fn(&str) -> Option<String>>,
    ) -> HtmlExportOptions<'a> {
        HtmlExportOptions {
            title,
            palette: palette.to_export(),
            light_print,
            show_toc,
            english,
            base_dir,
            inline_local_images,
            highlight_code,
            render_mermaid,
        }
    }

    fn handle_html_export_action(
        &mut self,
        action: crate::desktop::export_dialog::HtmlExportAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::desktop::export_dialog::HtmlExportAction;
        match action {
            HtmlExportAction::ToggleToc(v) => {
                self.export.html_show_toc = v;
                cx.notify();
                return;
            }
            HtmlExportAction::SetTheme(id) => {
                self.export.html_theme_id = id;
                cx.notify();
                return;
            }
            HtmlExportAction::PreviewBrowser | HtmlExportAction::CopyHtml => {}
        }
        if self.export.running || !self.read_export_inputs(cx) {
            return;
        }
        let Some(source) = self.export_document(cx) else {
            self.export
                .set_form_error(tr(self.prefs.language, "export.source_closed"));
            cx.notify();
            return;
        };
        let is_browser = matches!(action, HtmlExportAction::PreviewBrowser);
        let palette = self.resolve_html_export_palette(window);
        let light_print = self.export.html_light_print;
        let show_toc = self.export.html_show_toc;
        let inline_imgs = self.export.inline_html_images;
        let has_theme_override = self.export.html_theme_id.is_some();
        let english = self.prefs.language.is_english();
        let title = self.export.metadata.title.clone();
        self.export.running = true;
        self.export.error = None;
        cx.notify();
        let ent = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            let preview_path = std::env::temp_dir().join("marktype-preview.html");
            let dest_for_bg = is_browser.then(|| preview_path.clone());
            let result: Result<Option<String>, String> = cx
                .background_executor()
                .spawn(async move {
                    let mermaid_pal = if light_print && !has_theme_override {
                        THEME_FAMILIES[0].light
                    } else {
                        palette
                    };
                    let mermaid_cb = |code: &str| -> Option<String> {
                        render_mermaid_svg(code, mermaid_pal).map(|(svg, _, _)| svg)
                    };
                    let hl_cb = |lang: &str, code: &str| {
                        highlight::highlight_html(
                            lang,
                            code,
                            if light_print { false } else { palette.dark },
                        )
                    };
                    let opts = Self::build_html_export_options(
                        &title,
                        palette,
                        light_print,
                        show_toc,
                        english,
                        source.base_dir(),
                        inline_imgs,
                        Some(&hl_cb),
                        Some(&mermaid_cb),
                    );
                    if let Some(dest) = dest_for_bg {
                        let report = export_to_html_with_report(source.markdown(), opts, &dest);
                        write_atomic_file(&dest, report.html.as_bytes())
                            .map_err(|e| e.to_string())?;
                        Ok(None)
                    } else {
                        Ok(Some(crate::export::html::export_to_html(
                            source.markdown(),
                            opts,
                        )))
                    }
                })
                .await;
            let _ = cx.update(|_, cx| {
                ent.update(cx, |wb, cx| {
                    wb.export.running = false;
                    match result {
                        Ok(Some(html)) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(html));
                            wb.show_toast(
                                FeedbackTone::Success,
                                if english {
                                    "Copied HTML to clipboard."
                                } else {
                                    "已复制 HTML 到剪贴板。"
                                },
                                cx,
                            );
                        }
                        Ok(None) => {
                            cx.open_with_system(&preview_path);
                        }
                        Err(err) => {
                            wb.export.error = Some(err.clone());
                            wb.show_toast(FeedbackTone::Error, err, cx);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn run_export(&mut self, typ_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.export.running {
            return;
        }
        if !self.read_export_inputs(cx) {
            return;
        }
        let Some(source) = self.export_document(cx) else {
            self.export
                .set_form_error(tr(self.prefs.language, "export.source_closed"));
            cx.notify();
            return;
        };
        if source.is_merged()
            && self.export.format == ExportFormat::Html
            && !self.export.inline_html_images
        {
            self.export
                .set_form_error(if self.prefs.language.is_english() {
                    "Enable embedded images to export merged HTML.".into()
                } else {
                    "导出合并 HTML 请开启内嵌图片，以免丢失暂存资源。".into()
                });
            cx.notify();
            return;
        }

        let ext = match (self.export.format, typ_only) {
            (ExportFormat::Html, _) => "html",
            (ExportFormat::TypstPdf, true) => "typ",
            (ExportFormat::TypstPdf, false) => "pdf",
        };
        let stem = source.stem();
        let suggested = format!("{stem}.{ext}");
        let start_dir = source
            .path()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(default_user_dir);

        let rx = cx.prompt_for_new_path(&start_dir, Some(&suggested));
        let fmt = self.export.format;
        let mut meta = self.export.metadata.clone();
        meta.print_friendly = Some(self.export.light_print);
        let template_id = self.export.template_id.clone();
        let template_path = self.export.template_path.clone();
        let custom_dir = (!self.preview).then(|| user_templates_dir(&self.app_data_dir));
        let palette = if self.export.format == ExportFormat::Html {
            self.resolve_html_export_palette(window)
        } else {
            self.current_palette(window)
        };
        let inline_imgs = self.export.inline_html_images;
        let light_print = self.export.html_light_print;
        let show_toc = self.export.html_show_toc;
        let has_theme_override = self.export.html_theme_id.is_some();
        let english_export = self.prefs.language.is_english();
        let ent = cx.entity();

        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(dest))) = rx.await else {
                return;
            };
            let Ok(true) = cx.update(|_, cx| {
                ent.update(cx, |wb, cx| {
                    if wb.export.running {
                        return false;
                    }
                    if export_overwrites_document(
                        &dest, source.path(), wb.tabs.iter().filter_map(|t| t.path.as_deref()).chain(source.inputs()),
                    ) {
                        wb.export.set_form_error(tr(wb.prefs.language, "export.destination_open"));
                        cx.notify();
                        return false;
                    }
                    if export_targets_template_dir(&dest, &user_templates_dir(&wb.app_data_dir)) {
                        wb.export.set_form_error(tr(wb.prefs.language, "export.destination_template"));
                        cx.notify();
                        return false;
                    }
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
                    true
                })
            }) else {
                return;
            };

            let dest_bg = dest.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mermaid_pal = if fmt == ExportFormat::TypstPdf || (light_print && !has_theme_override) {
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
                                source.markdown(),
                                Self::build_html_export_options(
                                    &meta.title,
                                    palette,
                                    light_print,
                                    show_toc,
                                    english_export,
                                    source.base_dir(),
                                    inline_imgs,
                                    Some(&hl_cb),
                                    Some(&mermaid_cb),
                                ),
                                &dest_bg,
                            );
                            write_atomic_file(&dest_bg, report.html.as_bytes()).map_err(|e| e.to_string())?;
                            let count = report.warnings.len();
                            let mut logs = report.warnings;
                            logs.push(dest_bg.display().to_string());
                            Ok((logs, count))
                        }
                        ExportFormat::TypstPdf => run_selected_export(TypstExportRequest {
                            markdown: source.markdown(),
                            source_dir: source.base_dir(),
                            output_pdf_path: &dest_bg,
                            output_typ_only: typ_only,
                            template_id: &template_id,
                            custom_templates_dir: custom_dir.as_deref(),
                            metadata: meta,
                            render_mermaid: Some(&mermaid_cb),
                        }, english_export, template_path.as_deref())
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
            let load_error = (mode != ViewMode::Source)
                .then(|| tab.writer.read(cx).prose.load_error().map(str::to_owned))
                .flatten();
            if self.find.open {
                self.refresh_find_matches(cx);
            }
            if let Some(err) = load_error {
                let msg = if self.prefs.language.is_english() {
                    format!("Could not switch to visual view: {err}")
                } else {
                    format!("无法切换到实时渲染：{err}")
                };
                self.show_toast(FeedbackTone::Warning, msg, cx);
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

    fn finish_reference_resize(&mut self, cx: &mut Context<Self>) {
        if self.reference_resizing.take().is_some() {
            self.prefs.reference_ratio = self.prefs.reference_ratio.clamp(0.25, 0.70);
            self.persist_prefs();
            cx.notify();
        }
    }

    fn tool_is_composing(&self, cx: &App) -> bool {
        let modal = match &self.overlay {
            OverlayKind::ImageProperties(form) => form.composing(cx),
            OverlayKind::ImageTools => self.image_tools.composing(cx),
            OverlayKind::Writing => self.writing.composing(cx),
            OverlayKind::CommandPalette => self.cmd_palette_input.read(cx).is_composing(),
            OverlayKind::WorkspaceSwitcher => self.ws_switcher_input.read(cx).is_composing(),
            OverlayKind::CodeLanguage { .. } => self.code_lang_input.read(cx).is_composing(),
            OverlayKind::Knowledge => self.knowledge.composing(cx),
            _ => false,
        };
        modal || self.knowledge.dock_composing(cx)
    }

    // Textarea handles Tab as an indent action before the key-down handler.
    // In these forms Tab moves focus. Explicit block indentation still works.
    fn capture_form_tab(&self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.overlay,
            OverlayKind::ImageProperties(_) | OverlayKind::Writing
        ) {
            if !self.tool_is_composing(cx) {
                self.traverse_modal(reverse, window, cx);
            }
            cx.stop_propagation();
        }
    }

    fn capture_modal_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tool_is_composing(cx) {
            return;
        }
        let key = ev.keystroke.key.as_str();
        if Self::is_popup_menu(&self.overlay) {
            let handled = if self.overlay == OverlayKind::Toolbox {
                self.toolbox_key(key, window, cx)
            } else {
                self.popup_key(key, window, cx)
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }
        if key == "tab"
            && Self::is_blocking_overlay(&self.overlay)
            && self.recording_shortcut_id.is_none()
            && !matches!(
                self.overlay,
                OverlayKind::CommandPalette
                    | OverlayKind::WorkspaceSwitcher
                    | OverlayKind::Knowledge
                    | OverlayKind::CodeLanguage { .. }
            )
        {
            self.traverse_modal(ev.keystroke.modifiers.shift, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.overlay == OverlayKind::None && self.handle_dock_key(ev, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.overlay == OverlayKind::Knowledge {
            self.knowledge_key(ev, window, cx);
            return;
        }
        if let OverlayKind::CodeLanguage {
            writer_id,
            node_pos,
            current,
            ..
        } = self.overlay.clone()
        {
            self.handle_code_lang_key(ev, writer_id, node_pos, &current, window, cx);
            return;
        }
        if matches!(
            self.overlay,
            OverlayKind::Lightbox(LightboxContent::Image { .. })
        ) && self.image_lightbox_key(&ev.keystroke.key, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.overlay == OverlayKind::ImageTools && ev.keystroke.key == "escape" {
            self.dismiss_image_tools(window, cx);
            cx.stop_propagation();
            return;
        }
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
                let display_binding = format_shortcut_display(&binding);
                if let Some(other) = app_conflict {
                    let lbl = if english {
                        other.label_en
                    } else {
                        other.label_zh
                    };
                    let msg = if english {
                        format!("Shortcut `{display_binding}` is already used by \"{lbl}\"")
                    } else {
                        format!("快捷键 `{display_binding}` 已被「{lbl}」占用")
                    };
                    self.shortcut_notice = Some((FeedbackTone::Warning, msg));
                } else if let Some(action) = canvas_conflict {
                    let msg = if english {
                        format!("Shortcut `{display_binding}` is reserved by {action}")
                    } else {
                        format!("快捷键 `{display_binding}` 已绑定到 {action}")
                    };
                    self.shortcut_notice = Some((FeedbackTone::Warning, msg));
                } else {
                    self.prefs.shortcuts.insert(target_id, binding.clone());
                    self.persist_prefs();
                    super::apply_custom_shortcuts(&self.prefs.shortcuts, cx);
                    let msg = if english {
                        format!("Updated shortcut to `{display_binding}`")
                    } else {
                        format!("已更新快捷键为 `{display_binding}`")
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
            let key = ev.keystroke.key.as_str();
            match key {
                "escape" => {
                    self.overlay = OverlayKind::None;
                    self.focus_tab(self.active_tab, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
                "up" | "down" | "pageup" | "pagedown" => {
                    let count = self.cmd_palette_count.get();
                    self.cmd_palette_selected =
                        palette::move_selection(key, self.cmd_palette_selected, count);
                    self.cmd_palette_scroll.scroll_to_item(
                        self.cmd_palette_selected,
                        gpui_kit::ScrollStrategy::Center,
                    );
                    cx.stop_propagation();
                    cx.notify();
                }
                "enter" | "return" => {
                    let rows = self.build_command_palette_rows(cx);
                    let idx = self.cmd_palette_selected.min(rows.len().saturating_sub(1));
                    if let Some((_, _, cb)) = rows.into_iter().nth(idx) {
                        cx.stop_propagation();
                        // Palette callbacks update this Workbench. Dispatch after releasing its borrow.
                        window.defer(cx, move |w, c| cb(w, c));
                    }
                }
                _ => {}
            }
            return;
        }

        if self.overlay == OverlayKind::Export && self.export.preview.is_some() {
            use crate::desktop::export_dialog::pdf_preview::PreviewAction;
            match ev.keystroke.key.as_str() {
                "escape" => self.pdf_preview(PreviewAction::Back, window, cx),
                "left" => self.pdf_preview(PreviewAction::Previous, window, cx),
                "right" => self.pdf_preview(PreviewAction::Next, window, cx),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        if self.overlay == OverlayKind::Export
            && let Some(gallery) = &self.export.gallery
        {
            if let Some(action) = gallery.key(&ev.keystroke.key, self.export.templates.len()) {
                self.gallery_action(action, window, cx);
                cx.stop_propagation();
            } else if !matches!(
                gallery.pane,
                GalleryPane::Create(_) | GalleryPane::Import(_)
            ) {
                cx.stop_propagation();
            }
            return;
        }
        if (self.overlay == OverlayKind::Settings(SettingsTab::Export)
            || (self.overlay == OverlayKind::Export
                && self.export.format == ExportFormat::TypstPdf))
            && ev.keystroke.key == "t"
            && ev.keystroke.modifiers.alt
            && !ev.keystroke.modifiers.control
            && !ev.keystroke.modifiers.shift
            && !ev.keystroke.modifiers.platform
        {
            self.gallery_action(GalleryAction::Open, window, cx);
            cx.stop_propagation();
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
            } else if !self.any_modal_input_focused(window, cx)
                && !(matches!(key, "space" | "enter" | "return")
                    && self.modal_focus.contains_focused(window, cx))
            {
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
                self.find.clear_results();
                if let Some(t) = self.tabs.get(self.active_tab) {
                    t.writer.update(cx, |v, cx| {
                        v.clear_search_highlights(cx);
                        v.focus(window, cx);
                    });
                }
                true
            } else if self.toc_narrow_open {
                self.toc_narrow_open = false;
                self.focus_tab(self.active_tab, window, cx);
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

    // The dialog and an empty end marker delimit its tab order. Jump back
    // inside at either edge, even when the first or last control is disabled.
    fn traverse_modal(&self, reverse: bool, window: &mut Window, cx: &mut App) {
        let edge = if reverse {
            &self.modal_end
        } else {
            &self.modal_focus
        };
        if !self.modal_focus.contains_focused(window, cx) {
            window.focus(edge, cx);
        }
        for _ in 0..2 {
            if reverse {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            if self.modal_focus.contains_focused(window, cx) {
                return;
            }
            window.focus(edge, cx);
        }
        window.focus(&self.modal_focus, cx);
    }

    fn popup_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "up" | "down" => self.popup_menu.move_selection(key == "down"),
            "enter" | "return" | "space" => {
                if let Some(action) = self.popup_menu.action(false) {
                    w.defer(cx, move |w, c| action(w, c));
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn is_popup_menu(overlay: &OverlayKind) -> bool {
        matches!(
            overlay,
            OverlayKind::FileMenu
                | OverlayKind::TabListMenu
                | OverlayKind::TabContextMenu { .. }
                | OverlayKind::SidebarContextMenu { .. }
                | OverlayKind::EditorContextMenu(_)
                | OverlayKind::Toolbox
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
                | OverlayKind::Knowledge
                | OverlayKind::ImageTools
                | OverlayKind::ChooseReference
                | OverlayKind::Writing
                | OverlayKind::Publish
                | OverlayKind::Revisions
                | OverlayKind::ShortcutsHelp
                | OverlayKind::Settings(_)
                | OverlayKind::Export
                | OverlayKind::LinkDialog
                | OverlayKind::CodeLanguage { .. }
                | OverlayKind::ImageProperties(_)
                | OverlayKind::S3Config(_)
                | OverlayKind::ImageDrop(_)
                | OverlayKind::ImageUploadResult
                | OverlayKind::PendingImages { .. }
                | OverlayKind::Lightbox(_)
                | OverlayKind::CloseConfirm { .. }
                | OverlayKind::DeleteFileConfirm { .. }
                | OverlayKind::ExitConfirm
                | OverlayKind::ConflictDialog { .. }
                | OverlayKind::ResetDefaultsConfirm
                | OverlayKind::UpdateDialog
        )
    }

    fn any_modal_input_focused(&self, window: &Window, cx: &App) -> bool {
        match self.overlay {
            OverlayKind::Knowledge => return self.knowledge.input_focused(window, cx),
            OverlayKind::ImageTools => return self.image_tools.input_focused(window, cx),
            OverlayKind::Publish => return self.publish.input_focused(window, cx),
            OverlayKind::Writing => return self.writing.input_focused(window, cx),
            _ => {}
        }
        if matches!(self.overlay, OverlayKind::PendingImages { .. }) {
            return false;
        }
        if let OverlayKind::S3Config(form) = &self.overlay {
            return form.input_focused(window, cx);
        }
        if let OverlayKind::ImageProperties(form) = &self.overlay {
            return form.input_focused(window, cx);
        }
        let inputs = [
            &self.cmd_palette_input,
            &self.ws_switcher_input,
            &self.exp_title_input,
            &self.exp_subtitle_input,
            &self.exp_author_input,
            &self.exp_date_input,
            &self.exp_margin_input,
            &self.exp_document_id_input,
            &self.font_search_input,
            &self.set_assets_input,
            &self.link_input,
            &self.code_lang_input,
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
        let active_overlay = self.overlay.underlying();
        self.publish.release_if_closed(active_overlay, cx);
        if *active_overlay != OverlayKind::Writing {
            self.writing.reset();
        }
        if *active_overlay != OverlayKind::Revisions {
            self.revisions = Default::default();
        }
        self.sync_theme(window, cx);
        if self.export_inputs_dirty {
            self.export_inputs_dirty = false;
            self.sync_export_inputs(window, cx);
        }
        if self.link_input_needs_focus {
            self.link_input_needs_focus = false;
            Self::focus_input(&self.link_input, window, cx);
        }
        if self.code_lang_input_needs_focus {
            self.code_lang_input_needs_focus = false;
            Self::focus_input(&self.code_lang_input, window, cx);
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
            sel_words,
        ) = if let Some(tab) = active_tab_ref {
            let c = tab.writer.read(cx);
            let lc = c.source_position();
            let headings = c.cached_headings();
            let active_heading = resolve_active_toc_heading(&headings, c.active_outline_pos());
            let (stats, _) = c.document_stats_and_crlf();
            let sel = c.selected_plain_text();
            let sel_words = if sel.trim().is_empty() {
                0
            } else {
                crate::mv_core::document::count_document_stats(&sel).words
            };
            (
                c.view_mode(),
                lc,
                c.paragraph_focus,
                c.typewriter,
                headings,
                active_heading,
                c.read_only,
                stats,
                sel_words,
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
                0,
            )
        };

        let zen = self.zen_mode;
        let sheet_inset = !zen && !window.is_maximized();
        let vp_size = window.viewport_size();
        let vp_w = f32::from(vp_size.width);
        let vp_h = f32::from(vp_size.height);
        let ui_sz = f32::from(self.prefs.ui_scale) + 0.5;
        let sidebar_shown = self.sidebar_visible(vp_w);
        let sidebar_w = clamp_sidebar_width(self.prefs.sidebar_width, vp_w);
        let sidebar_inset = if sidebar_shown {
            sidebar_w + PANEL_DIVIDER_WIDTH
        } else {
            0.0
        };
        let right_w = vp_w - sidebar_inset;
        let bar_w = if cfg!(target_os = "macos") {
            right_w.max(240.0)
        } else if cfg!(target_os = "windows") {
            (right_w - 138.0).max(240.0)
        } else {
            (right_w - 108.0).max(240.0)
        };
        let show_inline_tabs = true;
        let sheet_border_rgb = pal.sheet_border_rgb();
        let can_back = self.knowledge.can_navigate_back();
        let can_forward = self.knowledge.can_navigate_forward();
        let show_nav = bar_w >= 460. || self.tabs.len() < 2 || can_back || can_forward;
        let tab_overflows = f32::from(self.tab_scroll.max_offset().x) > 1.0;
        // Scroll buttons appear one frame after the strip first overflows.
        // Reveal the active tab again when that happens, without undoing
        // manual scrolling on ordinary repaints.
        let strip_w =
            bar_w - if show_nav { 49. } else { 0. } - if tab_overflows { 62. } else { 0. };
        if strip_w < self.last_tab_bar_width {
            self.tab_scroll.scroll_to_item(self.active_tab);
        }
        self.last_tab_bar_width = strip_w;
        let reference_w = self.reference_width(right_w);
        let canvas_w = toc::canvas_width(right_w, reference_w);
        let wide_canvas = !zen && canvas_w >= DOCKED_TOC_MIN_WIDTH;
        let has_headings = !toc_headings.is_empty();
        if !zen && wide_canvas && self.toc_narrow_open {
            self.toc_pinned = true;
            self.toc_narrow_open = false;
        } else if !zen
            && !wide_canvas
            && self.was_wide_canvas
            && self.toc_pinned
            && self.knowledge.dock_tab != knowledge::SidePanelTab::Outline
        {
            self.toc_narrow_open = true;
        }
        self.was_wide_canvas = !zen && wide_canvas;
        let wide_toc_open = !zen && wide_canvas && self.toc_pinned;
        let floating_panel = !wide_canvas && self.toc_narrow_open;
        let toc_open = wide_toc_open || floating_panel;
        if !toc_open && self.knowledge.dock_input_focused(window, cx) {
            self.focus_tab(self.active_tab, window, cx);
        }

        let menu_open = self.overlay == OverlayKind::FileMenu;
        let open_tabs =
            if show_inline_tabs || self.sidebar_open || self.overlay == OverlayKind::TabListMenu {
                self.build_open_tab_summaries(cx)
            } else {
                Vec::new()
            };
        let tab_count = self.tabs.len();

        let title_center: AnyElement = {
            // ScrollHandle indexes direct children. Keep one child per tab, including its separator.
            let mut strip = div()
                .flex()
                .items_end()
                .h_full()
                .gap(px(0.0))
                .pl(px(2.0))
                .pr(px(4.0));
            let inactive_text_rgb = mix_rgb(pal.ink, pal.muted, 0.65);
            let paper_rgb = pal.paper;

            for (idx, tab) in open_tabs.iter().enumerate() {
                let active = tab.active;
                let dirty = tab.dirty;
                let tab_ro = tab.read_only;
                let hovered = self.hovered_tab == Some(tab.id);
                let next_active_or_hovered = open_tabs
                    .get(idx + 1)
                    .is_some_and(|nt| nt.active || self.hovered_tab == Some(nt.id));
                let tab_id = tab.id;
                let title = gpui_kit::SharedString::from(format_titlebar_tab_label(&tab.label));
                let pinned = self.tools.pinned.contains(&tab.id);
                let group_size = if pinned {
                    self.tools.pinned.len()
                } else {
                    tab_count.saturating_sub(self.tools.pinned.len())
                };
                let tooltip = tab.tooltip.clone();

                let mut tab_pill = div()
                    .id(("tab-pill", tab_id))
                    .relative()
                    .h(px(34.0))
                    .min_w(px(116.0))
                    .max_w(px(if bar_w < 460. && tab_count > 1 {
                        124.
                    } else {
                        210.
                    }))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .when(active, |d| {
                        d.child(
                            div().absolute().inset_0().child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, _| {
                                        paint_plinth_active_tab(
                                            bounds,
                                            paper_rgb,
                                            sheet_border_rgb,
                                            window,
                                        );
                                    },
                                )
                                .size_full(),
                            ),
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
                    // GPUI consumes the click when a drag starts. Pressing a background
                    // tab to move it must not switch the document or reset the outline.
                    .on_click(cx.listener(move |wb, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(idx) = wb.tab_index(tab_id) {
                            wb.switch_to_tab(idx, window, cx);
                        }
                    }))
                    .when(group_size > 1, |pill| {
                        tab_drag::draggable(pill, tab_id, title.clone(), ui_sz, pal, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |wb, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(i) = wb.tab_index(tab_id) {
                                wb.close_tab_request(i, window, cx);
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            wb.overlay = OverlayKind::TabContextMenu {
                                tab_id,
                                anchor: ev.position,
                            };
                            cx.notify();
                        }),
                    );

                let tab_activate = div()
                    .id(("tab-activate", tab_id))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .tooltip(move |w, c| {
                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()).build(w, c)
                    })
                    .when(pinned, |d| {
                        d.child(div().text_color(rgb(pal.accent)).child("◆"))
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
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(if active || hovered {
                                pal.ink
                            } else {
                                inactive_text_rgb
                            }))
                            .child(title),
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
                                if let Some(i) = wb.tab_index(tab_id) {
                                    wb.close_tab_request(i, window, cx);
                                }
                            }),
                        )
                        .child(div().size(px(6.0)).rounded_full().bg(rgb(pal.accent)))
                        .into_any_element()
                } else if active || hovered {
                    if pinned {
                        Button::new(("tab-unpin", tab_id))
                            .ghost()
                            .size(px(18.0))
                            .p(px(0.0))
                            .rounded(px(4.0))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_color(Palette::hsla(pal.accent))
                            .tooltip(tr(lang, "tabs.unpin_tab"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |wb, _, window, cx| {
                                if let Some(i) = wb.tab_index(tab_id) {
                                    wb.toggle_pinned(i, window, cx);
                                }
                            }))
                            .child(icon("pin").with_size(px(11.0)))
                            .into_any_element()
                    } else {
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
                                if let Some(i) = wb.tab_index(tab_id) {
                                    wb.close_tab_request(i, window, cx);
                                }
                            }))
                            .child(icon("close").with_size(px(11.0)))
                            .into_any_element()
                    }
                } else {
                    div()
                        .w(px(18.0))
                        .h(px(18.0))
                        .flex_shrink_0()
                        .into_any_element()
                };

                tab_pill = tab_pill.child(
                    div()
                        .relative()
                        .size_full()
                        .pl(px(PLINTH_TAB_FILLET_R + 11.0))
                        .pr(px(PLINTH_TAB_FILLET_R + 7.0))
                        .pb(px(1.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(tab_activate)
                        .child(trailing),
                );
                let mut item = div()
                    .h_full()
                    .flex()
                    .items_end()
                    .flex_shrink_0()
                    .child(tab_pill);
                if idx + 1 < tab_count {
                    let show_sep = !active && !hovered && !next_active_or_hovered;
                    item = item.child(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .mb(px(10.0))
                            .flex_shrink_0()
                            .bg(if show_sep {
                                Palette::hsla_alpha(pal.edge(), 0.35)
                            } else {
                                transparent_black()
                            }),
                    );
                }
                strip = strip.child(item);
            }

            let cur_tab_scroll_x = f32::from(self.tab_scroll.offset().x);
            let max_tab_scroll_x = f32::from(self.tab_scroll.max_offset().x).max(0.0);
            let can_scroll_left = tab_overflows && cur_tab_scroll_x < -1.0;
            let can_scroll_right = tab_overflows && cur_tab_scroll_x > -(max_tab_scroll_x - 1.0);
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .when(tab_overflows, |d| {
                    d.child(
                        div()
                            .occlude()
                            .flex_shrink_0()
                            .pt(px(3.0))
                            .pl(px(4.0))
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .child(
                                IconButton::new(
                                    "tab-scroll-left",
                                    "chevron-left",
                                    tr(lang, "tabs.scroll_left"),
                                    pal,
                                )
                                .compact()
                                .quiet()
                                .disabled(!can_scroll_left)
                                .on_click(cx.listener(
                                    |wb, _, _, cx| {
                                        let cur = wb.tab_scroll.offset();
                                        let next_x = (f32::from(cur.x) + 180.0).min(0.0);
                                        wb.tab_scroll.set_offset(point(px(next_x), cur.y));
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                })
                .child(
                    strip
                        .id("tabs-scroll")
                        .occlude()
                        .flex_initial()
                        .min_w_0()
                        .h_full()
                        .overflow_x_scroll()
                        .track_scroll(&self.tab_scroll)
                        .on_drop(cx.listener(Self::drop_tab))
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
                .when(tab_overflows, |d| {
                    d.child(
                        div()
                            .occlude()
                            .flex_shrink_0()
                            .pt(px(3.0))
                            .pl(px(2.0))
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .child(
                                IconButton::new(
                                    "tab-scroll-right",
                                    "chevron-right",
                                    tr(lang, "tabs.scroll_right"),
                                    pal,
                                )
                                .compact()
                                .quiet()
                                .disabled(!can_scroll_right)
                                .on_click(cx.listener(
                                    |wb, _, _, cx| {
                                        let cur = wb.tab_scroll.offset();
                                        let max_x =
                                            f32::from(wb.tab_scroll.max_offset().x).max(0.0);
                                        let next_x = (f32::from(cur.x) - 180.0).max(-max_x);
                                        wb.tab_scroll.set_offset(point(px(next_x), cur.y));
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                })
                .child(
                    div()
                        .occlude()
                        .flex_shrink_0()
                        .pt(px(3.0))
                        .pl(px(4.0))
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
        };

        // Right-pane 38px sheet header TitleBar: optional collapsed controls + `← →` + left-aligned tabs + `+` + drag region + `⌄` + `···` + window controls
        let mut bar_row = div()
            // Reserve the window buttons even when the tab strip overflows.
            .when(cfg!(target_os = "windows"), |d| d.max_w(px(bar_w)))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .items_center();

        if !sidebar_shown {
            bar_row = bar_row.child(
                div()
                    .occlude()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .pt(px(3.0))
                    .pl(px(8.0))
                    .pr(px(6.0))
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
                            wb.set_sidebar_open(true, cx);
                        })),
                    ),
            );
        } else {
            bar_row = bar_row.pl(px(10.0));
        }

        let back_tip = if english {
            "Back (Ctrl+Alt+Left)"
        } else {
            "后退 (Ctrl+Alt+Left)"
        };
        let fwd_tip = if english {
            "Forward (Ctrl+Alt+Right)"
        } else {
            "前进 (Ctrl+Alt+Right)"
        };
        let nav_arrows = div()
            .occlude()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(1.0))
            .pt(px(3.0))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(
                Button::new("tb-nav-back")
                    .ghost()
                    .size(px(24.0))
                    .p(px(0.0))
                    .rounded(px(RADIUS_MD))
                    .disabled(!can_back)
                    .text_color(if can_back {
                        Palette::hsla(pal.muted)
                    } else {
                        Palette::hsla_alpha(pal.muted, 0.34)
                    })
                    .tooltip(back_tip)
                    .when(can_back, |b| b.cursor_pointer())
                    .on_click(cx.listener(|wb, _, window, cx| {
                        wb.navigate_history(false, window, cx);
                    }))
                    .child(icon("arrow-left").with_size(px(13.5))),
            )
            .child(
                Button::new("tb-nav-forward")
                    .ghost()
                    .size(px(24.0))
                    .p(px(0.0))
                    .rounded(px(RADIUS_MD))
                    .disabled(!can_forward)
                    .text_color(if can_forward {
                        Palette::hsla(pal.muted)
                    } else {
                        Palette::hsla_alpha(pal.muted, 0.34)
                    })
                    .tooltip(fwd_tip)
                    .when(can_forward, |b| b.cursor_pointer())
                    .on_click(cx.listener(|wb, _, window, cx| {
                        wb.navigate_history(true, window, cx);
                    }))
                    .child(icon("arrow-right").with_size(px(13.5))),
            );
        if show_nav {
            bar_row = bar_row.child(nav_arrows);
        }

        let title_bar = TitleBar::new()
            .window_controls(cfg!(target_os = "linux"))
            .h(px(38.0))
            .pl_0()
            .bg(transparent_black())
            .border_b_0();
        let more_tip = if english {
            "Writing & Document Tools"
        } else {
            "写作与文档工具"
        };
        let mut right_controls = div()
            .occlude()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.0))
            .pt(px(3.0))
            .pl(px(4.0))
            .pr(if cfg!(target_os = "macos") {
                px(8.0)
            } else {
                px(4.0)
            })
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .when(tab_count > 1, |d| {
                d.child(
                    IconButton::new("tab-list-btn", "chevron", tr(lang, "tabs.tab_list"), pal)
                        .compact()
                        .quiet()
                        .active(self.overlay == OverlayKind::TabListMenu)
                        .on_click(cx.listener(|wb, _, _, cx| {
                            wb.overlay = if wb.overlay == OverlayKind::TabListMenu {
                                OverlayKind::None
                            } else {
                                wb.popup_menu.select(wb.active_tab);
                                OverlayKind::TabListMenu
                            };
                            cx.notify();
                        })),
                )
            })
            .child(
                IconButton::new("tb-more-btn", "more", more_tip, pal)
                    .compact()
                    .quiet()
                    .active(self.overlay == OverlayKind::Toolbox)
                    .on_click(cx.listener(|wb, _, window, cx| {
                        wb.run_tool(Tool::Hub, window, cx);
                    })),
            );
        #[cfg(not(target_os = "macos"))]
        {
            right_controls = right_controls.child(
                div()
                    .ml(px(2.0))
                    .w(px(1.0))
                    .h(px(14.0))
                    .bg(Palette::hsla_alpha(pal.border, 0.72)),
            );
        }
        #[allow(unused_mut)]
        let mut title_bar = title_bar.child(bar_row.child(title_center).child(right_controls));
        #[cfg(target_os = "windows")]
        {
            let win_hover_bg = Palette::hsla_alpha(pal.ink, if pal.dark { 0.09 } else { 0.06 });
            let win_active_bg = Palette::hsla_alpha(pal.ink, if pal.dark { 0.14 } else { 0.10 });
            let maximized = window.is_maximized();
            let min_tip = if english { "Minimize" } else { "最小化" };
            let max_tip = if maximized {
                if english { "Restore" } else { "还原" }
            } else if english {
                "Maximize"
            } else {
                "最大化"
            };
            let close_tip = if english { "Close" } else { "关闭" };
            let max_icon = if maximized {
                IconName::WindowRestore
            } else {
                IconName::WindowMaximize
            };
            let win_btn =
                |id: &'static str, icon_name: IconName, tip: &'static str, is_close: bool| {
                    div()
                        .id(id)
                        .w(px(44.0))
                        .h_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(pal.ink))
                        .cursor_pointer()
                        .hover(move |s| {
                            if is_close {
                                s.bg(rgb(0xC42B1C)).text_color(rgb(0xFFFFFF))
                            } else {
                                s.bg(win_hover_bg)
                            }
                        })
                        .active(move |s| {
                            if is_close {
                                s.bg(rgb(0xB32719)).text_color(rgb(0xFFFFFF))
                            } else {
                                s.bg(win_active_bg)
                            }
                        })
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx)
                        })
                        .child(gpui_kit::component::Icon::new(icon_name).small())
                };
            let win_controls = div()
                .occlude()
                .flex_shrink_0()
                .h(px(37.0))
                .self_start()
                .flex()
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(
                    win_btn("win-btn-min", IconName::WindowMinimize, min_tip, false)
                        .on_click(|_, window, _| window.minimize_window()),
                )
                .child(
                    win_btn("win-btn-max", max_icon, max_tip, false)
                        .on_click(|_, _, _| marktype_win::window::toggle_active_window_maximize()),
                )
                .child(
                    win_btn("win-btn-close", IconName::WindowClose, close_tip, true).on_click(
                        cx.listener(|wb, _, window, cx| {
                            if wb.handle_window_should_close(window, cx) {
                                window.remove_window();
                            }
                        }),
                    ),
                );
            title_bar = title_bar.child(win_controls);
        }

        // Full-height Sidebar + Center Canvas + Docked/Floating TOC
        let active_writer = self.tabs.get(self.active_tab).map(|t| t.writer.clone());
        let active_file_path = self.tabs.get(self.active_tab).and_then(|t| t.path.clone());

        let sidebar_el = if sidebar_shown {
            let ent_menu = cx.entity();
            let ent_sb = cx.entity();
            let ent_ws_sb = cx.entity();
            let ent_sec_recent = cx.entity();
            let ent_new_doc = cx.entity();
            let ent_folder = cx.entity();
            let ent_refresh = cx.entity();
            let ent_more = cx.entity();
            let ent_new_file = cx.entity();
            let ent_entry = cx.entity();
            let ent_subdir = cx.entity();
            let ent_sb_ctx = cx.entity();
            let ent_rm_recent = cx.entity();
            let ent_clr_recent = cx.entity();
            let ent_settings_sb = cx.entity();
            let ent_cmd_sb = cx.entity();
            let pinned_files = self
                .folder_root
                .as_deref()
                .map(|r| self.prefs.workspace_pinned_files(r))
                .unwrap_or(&[]);
            let context_target = match &self.overlay {
                OverlayKind::SidebarContextMenu { path, .. } => Some(path.as_path()),
                _ => None,
            };
            Some(render_sidebar(
                SidebarProps {
                    lang,
                    palette: pal,
                    ui_font_size: ui_sz,
                    width: sidebar_w,
                    recent_paths: &self.recent_paths,
                    folder_root: self.folder_root.as_deref(),
                    entries: &self.folder_entries,
                    scanning: self.folder_scan.is_some(),
                    visible_limit: self.folder_visible,
                    collapsed_folders: &self.collapsed_folders,
                    pinned_files,
                    active_file: active_file_path.as_deref(),
                    context_target,
                    scroll_handle: &self.sidebar_scroll,
                    recent_expanded: self.sidebar_recent_expanded,
                    menu_open,
                    menu_shortcut_hint: String::new(),
                    sidebar_shortcut_hint: self.format_shortcut_hint("toggle_sidebar"),
                    workspace_shortcut_hint: self.format_shortcut_hint("switch_workspace"),
                    settings_shortcut_hint: self.format_shortcut_hint("settings"),
                    command_palette_shortcut_hint: self.format_shortcut_hint("command_palette"),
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
                            let next = !wb.sidebar_open;
                            wb.set_sidebar_open(next, cx);
                        });
                    }),
                    on_switch_workspace: Rc::new(move |w, cx| {
                        ent_ws_sb.update(cx, |wb, cx| {
                            wb.open_workspace_switcher(w, cx);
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
                    on_open_folder: Rc::new(move |w, cx| {
                        ent_folder.update(cx, |wb, cx| wb.prompt_open_folder(w, cx))
                    }),
                    on_refresh_folder: Rc::new(move |_, cx| {
                        ent_refresh.update(cx, |wb, cx| {
                            wb.refresh_folder(cx);
                            cx.notify();
                        });
                    }),
                    on_more_files: Rc::new(move |_, cx| {
                        ent_more.update(cx, |wb, cx| {
                            wb.folder_visible = wb.folder_visible.saturating_add(FOLDER_PAGE);
                            cx.notify();
                        });
                    }),
                    on_new_file: Rc::new(move |w, cx| {
                        ent_new_file.update(cx, |wb, cx| wb.create_new_file_in_folder(w, cx));
                    }),
                    on_open_entry: Rc::new(move |p, w, cx| {
                        ent_entry.update(cx, |wb, cx| {
                            wb.open_selected_file(p, w, cx);
                        });
                    }),
                    on_toggle_subdir: Rc::new(move |dir, _, cx| {
                        ent_subdir.update(cx, |wb, cx| wb.toggle_collapsed_folder(dir, cx));
                    }),
                    on_context_menu: Rc::new(move |path, is_dir, from_recent, anchor, _, cx| {
                        ent_sb_ctx.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::SidebarContextMenu {
                                path,
                                is_dir,
                                from_recent,
                                anchor,
                            };
                            cx.notify();
                        });
                    }),
                    on_remove_recent: Rc::new(move |p, _, cx| {
                        ent_rm_recent.update(cx, |wb, cx| wb.remove_recent_path(&p, cx));
                    }),
                    on_clear_recent: Rc::new(move |_, cx| {
                        ent_clr_recent.update(cx, |wb, cx| wb.clear_recent_paths(cx));
                    }),
                    on_open_settings: Rc::new(move |_, cx| {
                        ent_settings_sb.update(cx, |wb, cx| {
                            if wb.overlay == OverlayKind::Settings(SettingsTab::General) {
                                wb.overlay = OverlayKind::None;
                            } else {
                                wb.open_general_settings();
                            }
                            cx.notify();
                        });
                    }),
                    on_open_command_palette: Rc::new(move |w, cx| {
                        ent_cmd_sb.update(cx, |wb, cx| {
                            wb.cmd_palette_selected = 0;
                            wb.overlay = OverlayKind::CommandPalette;
                            wb.cmd_palette_input
                                .update(cx, |i, cx| i.set_value("", w, cx));
                            Self::focus_input(&wb.cmd_palette_input, w, cx);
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
        let toc_w = if floating_panel {
            self.prefs
                .toc_width
                .clamp(284., 380.)
                .min((canvas_w - 24.).max(240.))
        } else {
            clamp_toc_width(self.prefs.toc_width, canvas_w)
        };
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
        self.sync_dock_visibility(toc_open, window, cx);
        let mut toc_inline_panel = if toc_open {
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
            .on_click(cx.listener(move |wb, _, w, cx| {
                wb.toggle_toc(wide_canvas, cx);
                wb.focus_tab(wb.active_tab, w, cx);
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
            let dock_tab = self.knowledge.dock_tab;
            let dock_tab_btn =
                |id: &'static str, label_str: &'static str, tab: knowledge::SidePanelTab| {
                    let active = dock_tab == tab;
                    let active_bg = if pal.dark { pal.hover } else { pal.paper };
                    let active_border = pal.hairline_border();
                    div()
                        .id(id)
                        .h(px(24.0))
                        .px(px(if toc_w < 210. { 4. } else { 7. }))
                        .rounded(px(RADIUS_MD))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .when(active, |d| {
                            d.bg(rgb(active_bg))
                                .border_1()
                                .border_color(active_border)
                                .shadow_xs()
                                .text_color(rgb(pal.ink))
                                .font_weight(FontWeight::MEDIUM)
                        })
                        .when(!active, |d| {
                            d.text_color(rgb(pal.muted)).hover(move |s| {
                                s.bg(Palette::hsla_alpha(pal.hover, 0.7))
                                    .text_color(rgb(pal.ink))
                            })
                        })
                        .on_click(cx.listener(move |wb, _, w, cx| {
                            wb.set_side_panel_tab(tab, w, cx);
                        }))
                        .child(label_str)
                };
            let tabs_strip = div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .p(px(2.5))
                .rounded(px(RADIUS_LG))
                .bg(Palette::hsla(pal.surface))
                .border_1()
                .border_color(pal.hairline_border())
                .child(dock_tab_btn(
                    "dock-tab-outline",
                    if english { "Outline" } else { "目录" },
                    knowledge::SidePanelTab::Outline,
                ))
                .child(dock_tab_btn(
                    "dock-tab-links",
                    if english { "Links" } else { "链接" },
                    knowledge::SidePanelTab::Links,
                ))
                .child(dock_tab_btn(
                    "dock-tab-search",
                    if english { "Search" } else { "搜索" },
                    knowledge::SidePanelTab::Search,
                ));
            let controls = if toc_on_right {
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(switch_btn)
                    .child(collapse_btn)
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(collapse_btn)
                    .child(switch_btn)
            };
            let header = div()
                .pt(px(8.0))
                .px(px(10.0))
                .pb(px(4.0))
                .flex()
                .flex_shrink_0()
                .when(toc_w < if english { 255. } else { 218. }, |d| d.flex_col())
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .child(tabs_strip)
                .child(controls);
            let panel_body: AnyElement = match self.knowledge.dock_tab {
                knowledge::SidePanelTab::Outline => self
                    .render_toc_tree(&toc_headings, active_heading, pal, false, cx)
                    .into_any_element(),
                knowledge::SidePanelTab::Links | knowledge::SidePanelTab::Search => {
                    self.render_dock_results(pal, cx)
                }
            };
            Some(
                div()
                    .id("toc-inline")
                    .w(px(toc_w))
                    .flex_shrink_0()
                    .when(!floating_panel, |d| d.h_full())
                    .bg(rgb(pal.paper))
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(panel_body),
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
                    .w(px(PANEL_DIVIDER_WIDTH))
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
        if wide_toc_open
            && !toc_on_right
            && let Some(toc_panel) = toc_inline_panel.take()
            && let Some(handle) = toc_resize_handle.take()
        {
            center_row = center_row.child(toc_panel).child(handle);
        }

        let mut editor_pane = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_scroll(cx.listener(|wb, _, _, cx| {
                wb.sync_reference_scroll(cx);
            }));
        let has_selection = active_writer
            .as_ref()
            .is_some_and(|w| w.read(cx).has_selection());
        if let Some(writer) = active_writer {
            // Supply the new dock geometry before the child renders, including on the
            // very first frame after a toggle. A floating outline takes no space.
            let dock = if wide_toc_open {
                toc_w + PANEL_DIVIDER_WIDTH
            } else {
                0.0
            };
            let viewport = if reference_w > 0. {
                WriterViewport::new(canvas_w - dock, 0., 0.)
            } else if toc_on_right {
                WriterViewport::new(vp_w, sidebar_inset, dock)
            } else {
                WriterViewport::new(vp_w, sidebar_inset + dock, 0.0)
            };
            // A search result is a selection too. Do not cover it with editing tools.
            let suppress_bubble =
                self.find.open || floating_panel || self.knowledge.dock_input_focused(window, cx);
            let view = writer.read(cx);
            if view.viewport != viewport || view.suppress_bubble != suppress_bubble {
                writer.update(cx, |view, _| {
                    view.viewport = viewport;
                    view.suppress_bubble = suppress_bubble;
                });
            }
            let owner = writer.entity_id();
            editor_pane = editor_pane
                .on_drop(cx.listener(move |wb, paths: &ExternalPaths, window, cx| {
                    cx.stop_propagation();
                    if wb.can_open_external_paths() {
                        wb.drop_in_editor(owner, paths.paths(), window, cx);
                    }
                }))
                .child(writer);
        }
        if zen {
            let fp = pal.floating();
            let zen_lbl = tr(lang, "chrome.zen_exit");
            let show_zen_exit = self.zen_exit_hover;
            editor_pane = editor_pane.child(
                div()
                    .id("zen-exit-zone")
                    .absolute()
                    .top_0()
                    .right_0()
                    .w(px(220.0))
                    .h(px(64.0))
                    .pt(px(12.0))
                    .pr(px(16.0))
                    .flex()
                    .justify_end()
                    .items_start()
                    .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                        if wb.zen_exit_hover != *hovered {
                            wb.zen_exit_hover = *hovered;
                            cx.notify();
                        }
                    }))
                    .when(show_zen_exit, |d| {
                        d.child(
                            div().occlude().child(
                                Button::new("zen-exit-btn")
                                    .ghost()
                                    .h(px(28.0))
                                    .px(px(10.0))
                                    .rounded(px(999.0))
                                    .bg(Palette::hsla_alpha(fp.paper, 0.90))
                                    .border_1()
                                    .border_color(pal.floating_border())
                                    .shadow_sm()
                                    .text_color(Palette::hsla(fp.muted))
                                    .on_click(cx.listener(|wb, _, _, cx| {
                                        wb.toggle_zen_mode(cx);
                                    }))
                                    .child(div().text_size(px(ui_sz - 0.5)).child(zen_lbl)),
                            ),
                        )
                    }),
            );
        }
        if floating_panel {
            if let Some(panel) = toc_inline_panel.take() {
                editor_pane = editor_pane.child(
                    div()
                        .id("toc-peek-backdrop")
                        .occlude()
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|wb, _, w, cx| {
                                wb.toc_narrow_open = false;
                                wb.toc_hover = false;
                                wb.focus_tab(wb.active_tab, w, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|wb, _, w, cx| {
                                wb.toc_narrow_open = false;
                                wb.toc_hover = false;
                                wb.focus_tab(wb.active_tab, w, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .child(
                            panel
                                .occlude()
                                .absolute()
                                .top(px(10.))
                                .bottom(px(10.))
                                .when(toc_on_right, |d| d.right(px(10.)))
                                .when(!toc_on_right, |d| d.left(px(10.)))
                                .rounded(px(RADIUS_XL))
                                .border_1()
                                .border_color(pal.floating_border())
                                .shadow_lg()
                                .overflow_hidden()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                    cx.stop_propagation()
                                }),
                        ),
                );
            }
        } else if !zen
            && has_headings
            && !wide_toc_open
            && !self.find.open
            && !has_selection
            && (canvas_w >= 760. || !self.prefs.show_status_bar)
        {
            let show_card = self.toc_hover;
            let fp = pal.floating();
            let card_max_h = (vp_h - 140.0).clamp(180.0, 480.0);
            let bar_samples: Vec<(u8, bool)> = {
                let total = toc_headings.len();
                let max_bars = 8usize;
                if total <= max_bars {
                    toc_headings
                        .iter()
                        .enumerate()
                        .map(|(i, (_, lvl, _))| (*lvl, active_heading == Some(i)))
                        .collect()
                } else {
                    (0..max_bars)
                        .map(|slot| {
                            let start = slot * total / max_bars;
                            let end = ((slot + 1) * total / max_bars).max(start + 1).min(total);
                            let is_active =
                                active_heading.is_some_and(|idx| idx >= start && idx < end);
                            (toc_headings[start].1, is_active)
                        })
                        .collect()
                }
            };
            let toc_tip = format!(
                "{} ({})",
                tr(lang, "toc.expand"),
                format_shortcut_display("ctrl-shift-l")
            );
            let mut mini_bars = div()
                .id("toc-trigger")
                .px(px(if canvas_w < 760. { 3. } else { 4. }))
                .py(px(9.0))
                .rounded(px(RADIUS_LG))
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .when(toc_on_right, |d| d.items_end())
                .when(!toc_on_right, |d| d.items_start())
                .when(self.toc_narrow_open, |d| {
                    d.bg(Palette::hsla_alpha(
                        pal.ink,
                        if pal.dark { 0.08 } else { 0.05 },
                    ))
                })
                .hover(move |s| {
                    s.bg(Palette::hsla_alpha(
                        pal.ink,
                        if pal.dark { 0.08 } else { 0.05 },
                    ))
                })
                .tooltip(move |w, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(toc_tip.clone()).build(w, cx)
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |wb, _, _, cx| {
                    wb.toggle_toc(wide_canvas, cx);
                }));
            for (level, is_active) in bar_samples {
                let bar_w = match level {
                    1 => 18.0,
                    2 => 13.0,
                    _ => 9.0,
                } * if canvas_w < 760. { 0.65 } else { 1. };
                mini_bars = mini_bars.child(div().h(px(2.5)).w(px(bar_w)).rounded_full().bg(
                    if is_active {
                        Palette::hsla(pal.ink)
                    } else {
                        Palette::hsla_alpha(pal.muted, if pal.dark { 0.42 } else { 0.36 })
                    },
                ));
            }
            editor_pane = editor_pane.child(
                div()
                    .id("toc-float-zone")
                    .occlude()
                    .absolute()
                    .top(px(84.0))
                    .when(toc_on_right, |d| {
                        d.right(px(if canvas_w < 760. { 6. } else { 8. }))
                            .items_end()
                    })
                    .when(!toc_on_right, |d| d.left(px(14.0)).items_start())
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                        if wb.toc_hover != *hovered {
                            wb.toc_hover = *hovered;
                            cx.notify();
                        }
                    }))
                    .child(mini_bars)
                    .when(show_card, |d| {
                        let peek_w = toc_w.max(264.0).min((canvas_w - 32.0).max(240.0));
                        d.child(
                            div()
                                .id("toc-peek-card")
                                .w(px(peek_w))
                                .max_h(px(card_max_h))
                                .rounded(px(RADIUS_XL))
                                .bg(rgb(fp.paper))
                                .border_1()
                                .border_color(pal.floating_border())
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
                                    let r = w.editor.document.selection().range();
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
                            wb.find.clear_results();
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

        if reference_w > 0. {
            self.sync_reference_scroll(cx);
        }
        if reference_w > 0.
            && let Some(reference) = self.render_reference(reference_w, pal, cx)
        {
            let active_resize = self.reference_resizing.is_some();
            let line_w = if active_resize || self.reference_resize_hover {
                2.0
            } else {
                1.0
            };
            let line_color = if active_resize {
                Palette::hsla(pal.accent)
            } else if self.reference_resize_hover {
                Palette::hsla_alpha(pal.accent, 0.72)
            } else {
                Palette::hsla_alpha(pal.border, 0.45)
            };
            let ref_handle = div()
                .id("reference-resize-handle")
                .w(px(PANEL_DIVIDER_WIDTH))
                .flex_shrink_0()
                .h_full()
                .cursor_col_resize()
                .bg(rgb(pal.paper))
                .flex()
                .items_center()
                .justify_center()
                .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                    if wb.reference_resize_hover != *hovered {
                        wb.reference_resize_hover = *hovered;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            wb.prefs.reference_ratio = 0.46;
                            wb.reference_resizing = None;
                            wb.persist_prefs();
                            cx.notify();
                        } else {
                            wb.reference_resizing = Some(ReferenceResizeDrag {
                                start_x: f32::from(ev.position.x),
                                start_width: reference_w,
                                available: right_w.max(600.0),
                            });
                            cx.notify();
                        }
                    }),
                )
                .child(div().w(px(line_w)).h_full().bg(line_color));
            center_row = center_row.child(ref_handle).child(reference);
        }
        // Right-pane 34px bottom bar
        let source_active = active_mode == ViewMode::Source;
        let reading_active = active_mode == ViewMode::Reading;
        let ft_sz = ui_sz - 0.5;
        // Reserve status space before adding optional writing controls. On
        // smaller windows every mode remains available from the tools menu.
        let compact_footer =
            right_w < if english { 880. } else { 760. } || self.image_drops.has_pending();
        let icon_footer = right_w < if english { 690. } else { 585. };
        let floating_upload = zen || !self.prefs.show_status_bar || right_w < 860.;
        let neutral_active_bg = Palette::hsla_alpha(pal.ink, if pal.dark { 0.11 } else { 0.065 });
        let word_label = if self
            .pending_open
            .as_ref()
            .is_some_and(|start| start.elapsed() >= open::LOADING_NOTICE_DELAY)
        {
            if english {
                "Opening document…"
            } else {
                "正在打开文稿…"
            }
            .to_owned()
        } else {
            let base = format!(
                "{} {}  ·  {}",
                doc_stats.words,
                tr(lang, "chrome.words_unit"),
                tr_count(lang, "chrome.read_time_min", doc_stats.read_minutes)
            );
            if compact_footer {
                let count = if sel_words > 0 {
                    sel_words
                } else {
                    doc_stats.words
                };
                let unit = if sel_words > 0 {
                    self.tool_text("已选", "selected").to_owned()
                } else {
                    tr(lang, "chrome.words_unit")
                };
                format!("{count} {unit}")
            } else if sel_words > 0 {
                format!(
                    "{} {} / {}",
                    sel_words,
                    if english { "sel" } else { "已选" },
                    base
                )
            } else {
                base
            }
        };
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
        let cur_tab = self.tabs.get(self.active_tab);
        let retry_backup = active_dirty
            && !cur_tab.is_some_and(|t| t.conflict)
            && self.recovery.as_ref().is_some_and(|r| r.failed);
        let status_notice: Option<(String, u32)> = if cur_tab.is_some_and(|t| t.conflict) {
            Some((tr(lang, "status.conflict"), pal.danger))
        } else if retry_backup {
            Some((tr(lang, "status.backup_failed"), pal.danger))
        } else if active_dirty && cur_tab.is_some_and(TabState::needs_manual_save) {
            Some((tr(lang, "status.manual_save"), pal.warning))
        } else if read_only {
            Some((tr(lang, "status.readonly"), pal.muted))
        } else if active_dirty {
            let lbl = if cur_tab.is_some_and(|t| {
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

        let panel_label = match self.knowledge.dock_tab {
            knowledge::SidePanelTab::Outline => tr(lang, "toc.title"),
            knowledge::SidePanelTab::Links => self.tool_text("链接", "Links").to_owned(),
            knowledge::SidePanelTab::Search => self.tool_text("搜索", "Search").to_owned(),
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
                .text_color(Palette::hsla(if toc_open { pal.ink } else { pal.muted }))
                .tooltip(format!(
                    "{} ({})",
                    panel_label,
                    format_shortcut_display("ctrl-shift-l")
                ))
                .on_click(cx.listener(move |wb, _, w, cx| {
                    wb.toggle_toc(wide_canvas, cx);
                    wb.focus_tab(wb.active_tab, w, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(ft_sz))
                        .font_weight(if toc_open {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(icon("outline").with_size(px(14.0)))
                        .when(!icon_footer, |d| d.child(panel_label)),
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
                            .when(!icon_footer, |d| d.child(tr(lang, "chrome.source_short"))),
                    ),
            );
        }
        if !compact_footer {
            footer_left = footer_left
                .child(
                    Button::new("ft-focus-chip")
                        .ghost()
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .bg(if para_focus {
                            neutral_active_bg
                        } else {
                            transparent_black()
                        })
                        .text_color(Palette::hsla(if para_focus { pal.ink } else { pal.muted }))
                        .tooltip(format!(
                            "{} ({})",
                            if english {
                                "Focus Mode"
                            } else {
                                "段落聚焦"
                            },
                            self.format_shortcut_hint("toggle_paragraph_focus")
                        ))
                        .on_click(cx.listener(|wb, _, _, cx| {
                            wb.toggle_paragraph_focus_pref(cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(ft_sz))
                                .font_weight(if para_focus {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .child(if english { "Focus" } else { "聚焦" }),
                        ),
                )
                .child(
                    Button::new("ft-typewriter-chip")
                        .ghost()
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .bg(if typewriter {
                            neutral_active_bg
                        } else {
                            transparent_black()
                        })
                        .text_color(Palette::hsla(if typewriter { pal.ink } else { pal.muted }))
                        .tooltip(format!(
                            "{} ({})",
                            if english {
                                "Typewriter Scrolling"
                            } else {
                                "打字机滚动"
                            },
                            self.format_shortcut_hint("toggle_typewriter")
                        ))
                        .on_click(cx.listener(|wb, _, _, cx| {
                            wb.toggle_typewriter_pref(cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(ft_sz))
                                .font_weight(if typewriter {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .child(if english { "Typewriter" } else { "打字机" }),
                        ),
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
                            .when(!compact_footer, |d| d.child(pill_lbl)),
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
                        .when(!icon_footer, |d| {
                            d.child(tr(
                                lang,
                                if reading_active {
                                    "chrome.editing_short"
                                } else {
                                    "chrome.reading_short"
                                },
                            ))
                        }),
                ),
        );
        if self.prefs.daily_word_goal > 0 && !compact_footer {
            self.writing
                .counts
                .ensure_history_loaded(&self.app_data_dir, self.preview);
            let goal = self.prefs.daily_word_goal;
            let today_pos = self.writing.counts.today_words().max(0);
            let met = today_pos >= i64::from(goal);
            let goal_color = if met { pal.success } else { pal.muted };
            let goal_tip = if english {
                format!("Daily goal: {today_pos} / {goal} words")
            } else {
                format!("今日目标：{today_pos} / {goal} 字")
            };
            footer_right = footer_right.child(
                Button::new("ft-goal-pill")
                    .ghost()
                    .h(px(22.0))
                    .px(px(7.0))
                    .rounded(px(999.0))
                    .cursor_pointer()
                    .bg(Palette::hsla_alpha(
                        if met { pal.success } else { pal.accent },
                        if met { 0.14 } else { 0.08 },
                    ))
                    .text_color(Palette::hsla(goal_color))
                    .tooltip(goal_tip)
                    .on_click(cx.listener(|wb, _, w, c| wb.run_tool(Tool::Stats, w, c)))
                    .child(
                        div()
                            .text_size(px(ft_sz - 0.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{today_pos}/{goal}")),
                    ),
            );
        }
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
                    .on_click(cx.listener(|wb, _, w, c| wb.run_tool(Tool::Stats, w, c)))
                    .child(div().text_size(px(ft_sz)).child(word_label)),
            );
        if let Some((line, col)) = line_col
            && !icon_footer
        {
            footer_right = footer_right.child(
                div()
                    .text_size(px(ft_sz))
                    .text_color(Palette::hsla(pal.muted))
                    .child(format!("Ln {line}, Col {col}")),
            );
        }

        if !floating_upload && let Some(upload) = self.image_upload_status(pal, cx) {
            footer_left = footer_left.child(upload);
        }
        let status_bar = div()
            .h(px(31.0))
            .w_full()
            .px(px(14.0))
            .bg(rgb(pal.paper))
            .border_t_1()
            .border_color(Palette::hsla_alpha(pal.edge(), 0.32))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(ft_sz))
            .text_color(Palette::hsla(pal.muted))
            .child(footer_left)
            .child(footer_right);

        // GPUI resolves writer key bindings before a raw key-down listener.
        // A popup must own focus or arrows and Enter can edit the document.
        let popup = Self::is_popup_menu(&self.overlay);
        if popup && !self.wb_focus.is_focused(window) {
            window.focus(&self.wb_focus, cx);
        } else if self.popup_was_open
            && self.overlay == OverlayKind::None
            && self.wb_focus.is_focused(window)
        {
            self.focus_tab(self.active_tab, window, cx);
        }
        self.popup_was_open = popup;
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
            if !blocking_modal && !self.find.open && !self.knowledge.dock_input_focused(window, cx)
            {
                self.focus_tab(self.active_tab, window, cx);
            }
        }
        if matches!(self.overlay, OverlayKind::PendingImages { .. }) {
            // Esc must reach the confirmation even when a hidden form had focus.
            if !self.modal_focus.contains_focused(window, cx) {
                window.focus(&self.wb_focus, cx);
            }
        } else if entered_non_palette_modal
            && !matches!(
                self.overlay,
                OverlayKind::LinkDialog | OverlayKind::CodeLanguage { .. } | OverlayKind::Knowledge
            )
            && !self.any_modal_input_focused(window, cx)
        {
            if let OverlayKind::ImageProperties(form) = &self.overlay {
                Self::focus_input(&form.src, window, cx);
            } else {
                window.focus(&self.wb_focus, cx);
            }
        }
        self.modal_was_palette = is_palette;
        self.modal_was_settings = is_settings;

        let sidebar_resize_handle = if sidebar_shown {
            let active_resize = self.sidebar_resizing.is_some();
            let show_grip = active_resize || self.sidebar_resize_hover;
            let line_color = if active_resize {
                Palette::hsla(pal.accent)
            } else if self.sidebar_resize_hover {
                Palette::hsla_alpha(pal.accent, 0.72)
            } else {
                transparent_black()
            };
            Some(
                div()
                    .id("sidebar-resize-handle")
                    .w(px(PANEL_DIVIDER_WIDTH))
                    .flex_shrink_0()
                    .h_full()
                    .cursor_col_resize()
                    .bg(rgb(pal.shell_frame()))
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
                    .child(
                        div()
                            .w(px(2.0))
                            .when(show_grip, |d| d.h(px(48.0)).rounded_full())
                            .when(!show_grip, |d| d.h_full())
                            .bg(line_color),
                    ),
            )
        } else {
            None
        };

        let mut root = div()
            .id("marktype-workbench")
            .relative()
            .size_full()
            .bg(Palette::hsla(if zen {
                pal.paper
            } else {
                pal.shell_frame()
            }))
            .text_color(Palette::hsla(pal.ink))
            .font_family(ui_font)
            .track_focus(&self.wb_focus)
            .key_context(if blocking_modal {
                "MarkTypeModal"
            } else {
                "MarkType"
            })
            .capture_key_down(cx.listener(Self::capture_modal_key_down))
            .capture_action(
                cx.listener(|wb, _: &IndentInline, w, c| wb.capture_form_tab(false, w, c)),
            )
            .capture_action(
                cx.listener(|wb, _: &OutdentInline, w, c| wb.capture_form_tab(true, w, c)),
            )
            .capture_action(cx.listener(|wb, _: &crate::desktop::writer::Tab, w, c| {
                if wb.overlay == OverlayKind::None && wb.expand_snippet(w, c) {
                    c.stop_propagation();
                }
            }))
            .on_drop(cx.listener(|wb, paths: &ExternalPaths, window, cx| {
                if !Self::is_blocking_overlay(&wb.overlay) {
                    wb.open_external_paths(paths.paths().to_vec(), window, cx);
                }
            }))
            .on_action(cx.listener(|wb, _: &super::Toolbox, w, cx| wb.run_tool(Tool::Hub, w, cx)))
            .on_action(
                cx.listener(|wb, _: &super::WorkspaceSearch, w, cx| {
                    wb.run_tool(Tool::Search, w, cx)
                }),
            )
            .on_action(cx.listener(|wb, _: &super::NavBack, w, cx| wb.run_tool(Tool::Back, w, cx)))
            .on_action(
                cx.listener(|wb, _: &super::NavForward, w, cx| wb.run_tool(Tool::Forward, w, cx)),
            )
            .on_action(
                cx.listener(|wb, _: &super::ReopenTab, w, cx| wb.run_tool(Tool::Reopen, w, cx)),
            )
            .on_action(cx.listener(|wb, _: &super::NewFromTemplate, w, cx| {
                wb.run_tool(Tool::Template, w, cx)
            }))
            .on_action(
                cx.listener(|wb, _: &super::ShowHistory, w, cx| wb.run_tool(Tool::History, w, cx)),
            )
            .on_action(
                cx.listener(|wb, _: &super::ShowImages, w, cx| wb.run_tool(Tool::Images, w, cx)),
            )
            .on_action(
                cx.listener(|wb, _: &super::InsertSnippet, w, cx| {
                    wb.run_tool(Tool::Snippet, w, cx)
                }),
            )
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
            .on_action(cx.listener(move |wb, _: &super::ToggleSidebar, _, cx| {
                let next = if zen {
                    !wb.sidebar_open
                } else {
                    !sidebar_shown
                };
                wb.set_sidebar_open(next, cx);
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
            .on_action(cx.listener(|wb, _: &super::FindNext, _, cx| {
                if wb.find.open && !wb.find.query.is_empty() {
                    wb.step_find_match(true, cx);
                }
            }))
            .on_action(cx.listener(|wb, _: &super::FindPrev, _, cx| {
                if wb.find.open && !wb.find.query.is_empty() {
                    wb.step_find_match(false, cx);
                }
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
            .on_action(cx.listener(|wb, _: &super::ToggleZenMode, _, cx| {
                wb.toggle_zen_mode(cx);
            }))
            .on_action(cx.listener(|wb, _: &super::CommandPalette, window, cx| {
                wb.overlay = OverlayKind::CommandPalette;
                wb.cmd_palette_selected = 0;
                wb.cmd_palette_scroll
                    .scroll_to_item(0, gpui_kit::ScrollStrategy::Center);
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
                wb.open_general_settings();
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
                if wb.knowledge.is_committing() || wb.tool_is_composing(cx) {
                    cx.stop_propagation();
                    return;
                }
                if wb.overlay == OverlayKind::Toolbox {
                    wb.toolbox_key("escape", window, cx);
                    cx.stop_propagation();
                    return;
                }
                if wb.overlay == OverlayKind::ImageTools {
                    wb.dismiss_image_tools(window, cx);
                    return;
                }
                if wb.overlay == OverlayKind::Knowledge {
                    wb.close_knowledge(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if wb.overlay == OverlayKind::Export && wb.export.preview.is_some() {
                    wb.close_pdf_preview(cx);
                    cx.stop_propagation();
                    cx.notify();
                } else if wb.overlay == OverlayKind::Export && wb.export.gallery.is_some() {
                    wb.gallery_action(GalleryAction::Back, window, cx);
                    cx.stop_propagation();
                } else if wb.sidebar_resizing.is_some() {
                    wb.finish_sidebar_resize(cx);
                } else if wb.toc_resizing.is_some() {
                    wb.finish_toc_resize(cx);
                } else if wb.reference_resizing.is_some() {
                    wb.finish_reference_resize(cx);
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
                    wb.find.clear_results();
                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                        t.writer.update(cx, |v, cx| {
                            v.clear_search_highlights(cx);
                            v.focus(window, cx);
                        });
                    }
                    cx.notify();
                } else if wb.toc_narrow_open {
                    wb.toc_narrow_open = false;
                    wb.focus_tab(wb.active_tab, window, cx);
                    cx.notify();
                } else if wb.zen_mode {
                    wb.toggle_zen_mode(cx);
                }
            }))
            .on_action(cx.listener(|wb, _: &super::Quit, _, cx| {
                wb.request_quit(cx);
            }))
            .flex()
            .flex_row()
            .when_some(sidebar_el, |d, sb| d.child(sb))
            .when_some(sidebar_resize_handle, |d, handle| d.child(handle))
            .child({
                let maximized = window.is_maximized();
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    // Layer 1 (behind): Document paper card starting at y = 37px so its 1px top
                    // border occupies y = 37..38px right beneath the connected active tab.
                    .child(
                        div()
                            .size_full()
                            .when(!zen, |d| d.pt(px(37.0)))
                            .when(sheet_inset, |d| {
                                d.pr(px(6.0))
                                    .pb(px(6.0))
                                    .when(!sidebar_shown, |d| d.pl(px(6.0)))
                            })
                            .child(
                                div()
                                    .size_full()
                                    .flex()
                                    .flex_col()
                                    .bg(rgb(pal.paper))
                                    .overflow_hidden()
                                    .when(sheet_inset, |d| {
                                        d.rounded(px(10.0))
                                            .border_1()
                                            .border_color(rgb(sheet_border_rgb))
                                            .shadow_xs()
                                    })
                                    .when(!zen && maximized, |d| {
                                        d.border_t_1()
                                            .border_color(rgb(sheet_border_rgb))
                                            .when(sidebar_shown, |d| {
                                                d.border_l_1().rounded_tl(px(10.0))
                                            })
                                    })
                                    .child(center_row)
                                    .when(!zen && self.prefs.show_status_bar, |d| {
                                        d.child(status_bar)
                                    }),
                            ),
                    )
                    // Layer 2 (on top): Transparent 38px TitleBar spanning y = 0..38px so the
                    // active folder tab paints over the paper card's top border without clipping.
                    .when(!zen, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(38.0))
                                .child(title_bar),
                        )
                    })
            });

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

        if self.reference_resizing.is_some() {
            root = root.child(
                div()
                    .id("reference-resize-capture")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .cursor_col_resize()
                    .on_mouse_move(cx.listener(move |wb, ev: &MouseMoveEvent, _, cx| {
                        let Some(drag) = wb.reference_resizing else {
                            return;
                        };
                        if reference_w <= 0. || ev.pressed_button != Some(MouseButton::Left) {
                            wb.finish_reference_resize(cx);
                            return;
                        }
                        let cur_x = f32::from(ev.position.x);
                        let max_w = (drag.available - 320.0).max(260.0);
                        let next_w =
                            (drag.start_width + (drag.start_x - cur_x)).clamp(260.0, max_w);
                        let next_ratio = (next_w / drag.available).clamp(0.25, 0.70);
                        if (wb.prefs.reference_ratio - next_ratio).abs() >= 0.001 {
                            wb.prefs.reference_ratio = next_ratio;
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|wb, _, _, cx| wb.finish_reference_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|wb, _, _, cx| wb.finish_reference_resize(cx)),
                    ),
            );
        }

        // Keep keyboard focus in a dialog's own tab group, separate from
        // controls behind its backdrop. Popups have arrow navigation instead.
        if !Self::is_popup_menu(&self.overlay) {
            self.popup_menu.reset();
        }
        let (underlay, root) = if blocking_modal {
            (
                Some(root),
                div()
                    .id("modal-focus-group")
                    .absolute()
                    .inset_0()
                    .track_focus(&self.modal_focus)
                    .tab_group()
                    .tab_index(0)
                    .tab_stop(false),
            )
        } else {
            (None, root)
        };
        let root = match self.overlay.clone() {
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
                let mut menu = UiMenu::new("editor-context-menu", pal, &self.popup_menu);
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
                        div()
                            .absolute()
                            .top(px(top))
                            .left(px(left))
                            .child(menu.max_height(vp_h - top - 8.)),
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
                    UiMenu::new("file-menu", pal, &self.popup_menu)
                        .width(304.)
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
                            UiMenuRow::new(
                                "fm-tools",
                                self.tool_text("写作工具", "Writing tools"),
                                pal,
                            )
                            .icon_spacer()
                            .shortcut(format_shortcut_display("ctrl-alt-t"))
                            .on_click({
                                let ent = cx.entity();
                                move |w, cx| ent.update(cx, |wb, cx| wb.run_tool(Tool::Hub, w, cx))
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
                                            wb.cmd_palette_selected = 0;
                                            wb.cmd_palette_scroll.scroll_to_item(
                                                0,
                                                gpui_kit::ScrollStrategy::Center,
                                            );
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
                                            wb.open_general_settings();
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
                let mut menu = UiMenu::new("tab-list-menu", pal, &self.popup_menu)
                    .width(260.0)
                    .max_height((vp_h - 56.0).max(80.0));
                for summary in &open_tabs {
                    let tab_id = summary.id;
                    let ent = cx.entity();
                    let label = if summary.dirty {
                        format!("{}  •", summary.label)
                    } else {
                        summary.label.clone()
                    };
                    let mut row = UiMenuRow::new(("tlm-item", summary.id), label, pal)
                        .active(summary.active)
                        .on_click(move |w, cx| {
                            ent.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::None;
                                if let Some(idx) = wb.tab_index(tab_id) {
                                    wb.switch_to_tab(idx, w, cx);
                                }
                            });
                        });
                    if summary.pinned {
                        row = row.editor_icon("pin");
                    } else {
                        row = row.icon_spacer();
                    }
                    menu = menu.item(row);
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
            OverlayKind::TabContextMenu { tab_id, anchor } => {
                if let Some(menu) = self.tab_context_menu(tab_id, pal, cx) {
                    let left = f32::from(anchor.x)
                        .clamp(12.0, (vp_w - menu.panel_width() - 12.).max(12.0));
                    let top = f32::from(anchor.y).clamp(38.0, (vp_h - 395.0).max(38.0));
                    root.child(
                        self.wrap_popup_menu(
                            div()
                                .absolute()
                                .top(px(top))
                                .left(px(left))
                                .child(menu.max_height(vp_h - top - 8.)),
                            cx,
                        ),
                    )
                } else {
                    self.overlay = OverlayKind::None;
                    root
                }
            }
            OverlayKind::SidebarContextMenu {
                path,
                is_dir,
                from_recent,
                anchor,
            } => {
                let menu = self.sidebar_context_menu(&path, is_dir, from_recent, pal, cx);
                let est_h = if !is_dir && !from_recent {
                    420.0
                } else {
                    220.0
                };
                let left =
                    f32::from(anchor.x).clamp(12.0, (vp_w - menu.panel_width() - 12.).max(12.0));
                let top = f32::from(anchor.y).clamp(38.0, (vp_h - est_h).max(38.0));
                root.child(
                    self.wrap_popup_menu(
                        div()
                            .absolute()
                            .top(px(top))
                            .left(px(left))
                            .child(menu.max_height(vp_h - top - 8.)),
                        cx,
                    ),
                )
            }
            OverlayKind::Knowledge => root.child(self.render_knowledge(pal, window, cx)),
            OverlayKind::ImageTools => root.child(self.render_image_tools(pal, window, cx)),
            OverlayKind::Publish => root.child(self.render_publish(pal, window, cx)),
            OverlayKind::Toolbox => root.child(self.render_toolbox(
                active_mode,
                wide_canvas,
                toc_open,
                vp_w,
                vp_h,
                pal,
                cx,
            )),
            OverlayKind::ChooseReference => root.child(self.render_reference_picker(pal, cx)),
            OverlayKind::Writing => root.child(self.render_writing(pal, window, cx)),
            OverlayKind::Revisions => root.child(self.render_revisions(pal, window, cx)),
            OverlayKind::CommandPalette => {
                root.child(self.render_command_palette_overlay(lang, pal, vp_h, cx))
            }
            OverlayKind::WorkspaceSwitcher => {
                root.child(self.render_workspace_switcher_overlay(lang, pal, cx))
            }
            OverlayKind::ShortcutsHelp => {
                root.child(self.render_shortcuts_help_overlay(lang, pal, cx))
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
                let ent_library = cx.entity();
                let ent_s3 = cx.entity();
                let ent_tb = cx.entity();
                let ent_tr = cx.entity();
                let ent_tc = cx.entity();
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
                        typst_status: &self.export.typst_status,
                        export_running: self.export.running,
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
                        on_configure_s3: Rc::new(move |w, cx| {
                            ent_s3.update(cx, |wb, cx| wb.open_s3_config(w, cx));
                        }),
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
                                let prev_auto_save = wb.prefs.auto_save;
                                let previous_destination = wb.prefs.image_destination;
                                mutator(&mut wb.prefs);
                                wb.prefs = wb.prefs.clone().clamped();
                                if wb.prefs.auto_save != prev_auto_save {
                                    if wb.prefs.auto_save {
                                        let now = Instant::now();
                                        wb.auto_save_first_dirty = Some(now);
                                        wb.auto_save_last_edit = Some(now);
                                    } else {
                                        wb.auto_save_first_dirty = None;
                                        wb.auto_save_last_edit = None;
                                    }
                                }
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
                                if wb.prefs_error.is_some()
                                    && wb.prefs.image_destination
                                        == crate::preferences::ImageDestination::Remote
                                {
                                    wb.prefs.image_destination = previous_destination;
                                }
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
                        on_reset_defaults: Rc::new(move |_, cx| {
                            ent8.update(cx, |wb, cx| {
                                wb.overlay = OverlayKind::ResetDefaultsConfirm;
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
                        on_template_library: Rc::new(move |w, cx| {
                            ent_library
                                .update(cx, |wb, cx| wb.gallery_action(GalleryAction::Open, w, cx));
                        }),
                        on_browse_typst: Rc::new(move |w, cx| {
                            ent_tb.update(cx, |wb, cx| wb.browse_typst_binary(w, cx));
                        }),
                        on_redetect_typst: Rc::new(move |_, cx| {
                            ent_tr.update(cx, |wb, cx| {
                                wb.refresh_typst_status(cx);
                                cx.notify();
                            });
                        }),
                        on_clear_typst_path: Rc::new(move |_, cx| {
                            ent_tc.update(cx, |wb, cx| {
                                wb.prefs.typst_bin_path.clear();
                                wb.persist_prefs();
                                wb.refresh_typst_status(cx);
                                cx.notify();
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
                let ent_layout = ent.clone();
                let ent_go = ent.clone();
                let ent_preview = ent.clone();
                let ent_open = ent.clone();
                let ent_rev = ent.clone();
                let ent_tb = ent.clone();
                let ent_tr = ent.clone();
                let ent_cl = ent.clone();
                root.child(render_export_dialog(
                    &self.export,
                    window,
                    lang,
                    pal,
                    &self.exp_title_input,
                    &self.exp_subtitle_input,
                    &self.exp_author_input,
                    &self.exp_date_input,
                    &self.exp_margin_input,
                    &self.exp_document_id_input,
                    Rc::new(move |fmt, _, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.export.format = fmt;
                            cx.notify();
                        });
                    }),
                    Rc::new(move |action, w, cx| {
                        ent_t.update(cx, |wb, cx| wb.gallery_action(action, w, cx));
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_c.update(cx, |wb, cx| {
                            wb.export.metadata.show_cover = v;
                            wb.export.choices.cover = Some(v);
                            cx.notify();
                        });
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_toc.update(cx, |wb, cx| {
                            wb.export.metadata.show_toc = v;
                            wb.export.choices.toc = Some(v);
                            cx.notify();
                        });
                    }),
                    Rc::new(move |d, _, cx| {
                        ent_td.update(cx, |wb, cx| {
                            wb.export.metadata.toc_depth = (d as u8).clamp(1, 5);
                            wb.export.choices.depth = Some(wb.export.metadata.toc_depth);
                            cx.notify();
                        });
                    }),
                    Rc::new(move |v, _, cx| {
                        ent_sh.update(cx, |wb, cx| {
                            wb.export.metadata.shift_headings = v;
                            wb.export.choices.shift = Some(v);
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
                            wb.export.html_light_print = v;
                            cx.notify();
                        });
                    }),
                    Rc::new({
                        let ent_html = cx.entity();
                        move |action, w, cx| {
                            ent_html.update(cx, |wb, cx| {
                                wb.handle_html_export_action(action, w, cx);
                            });
                        }
                    }),
                    Rc::new(move |action, cx| {
                        ent_layout.update(cx, |wb, cx| {
                            wb.export.update_layout(action);
                            cx.notify();
                        });
                    }),
                    Rc::new(move |typ_only, w, cx| {
                        ent_go.update(cx, |wb, cx| wb.run_export(typ_only, w, cx));
                    }),
                    Rc::new(move |action, w, cx| {
                        ent_preview.update(cx, |wb, cx| wb.pdf_preview(action, w, cx));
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
                        ent_tb.update(cx, |wb, cx| wb.browse_typst_binary(w, cx));
                    }),
                    Rc::new(move |_, cx| {
                        ent_tr.update(cx, |wb, cx| {
                            wb.refresh_typst_status(cx);
                            cx.notify();
                        });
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
            OverlayKind::ImageProperties(form) => {
                root.child(self.render_image_properties(&form, pal, cx))
            }
            OverlayKind::CodeLanguage {
                writer_id,
                node_pos,
                anchor,
                current,
            } => root.child(self.render_code_language_picker(
                writer_id, node_pos, anchor, &current, vp_w, vp_h, pal, cx,
            )),
            OverlayKind::S3Config(form) => root.child(self.render_s3_config(&form, pal, cx)),
            OverlayKind::ImageDrop(request) => {
                root.child(self.render_drop_choice(request, pal, cx))
            }
            OverlayKind::ImageUploadResult => root.child(self.render_upload_result(pal, cx)),
            OverlayKind::Lightbox(LightboxContent::Image {
                ref path,
                ref caption,
                ref url,
            }) => root.child(self.render_image_lightbox(path, caption, url, pal, window, cx)),
            OverlayKind::Lightbox(ref content) => {
                let ent_d = cx.entity();
                let close_lbl = if english { "Close" } else { "关闭" };
                let (title, body_el): (&'static str, AnyElement) = match content {
                    LightboxContent::Image { .. } => unreachable!("dedicated image viewer"),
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
            OverlayKind::DeleteFileConfirm { path } => {
                let en = lang.is_english();
                let name = Self::workspace_display_name(&path);
                let rel_or_full = self
                    .folder_root
                    .as_deref()
                    .and_then(|root| path.strip_prefix(root).ok())
                    .map(display_path)
                    .unwrap_or_else(|| display_path(&path));
                let has_dirty_tab = self.tabs.iter().any(|t| {
                    t.path
                        .as_deref()
                        .is_some_and(|p| same_workspace_path(p, &path))
                        && t.is_dirty(cx)
                });
                let ent_d = cx.entity();
                let del_path = path.clone();
                root.child(
                    UiDialog::new(
                        "delete-file-confirm",
                        if en { "Delete Document" } else { "删除文档" },
                        pal,
                    )
                    .width(420.0)
                    .on_dismiss(move |_, cx| {
                        ent_d.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::None;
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
                                    .text_color(Palette::hsla(pal.ink))
                                    .child(if en {
                                        format!(
                                            "Delete \"{name}\" from disk? This cannot be undone."
                                        )
                                    } else {
                                        format!("确定要从磁盘永久删除“{name}”吗？此操作无法撤销。")
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(Palette::hsla(pal.muted))
                                    .child(rel_or_full),
                            )
                            .when(has_dirty_tab, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(Palette::hsla(pal.danger))
                                        .child(if en {
                                            "Warning: an open tab for this file has unsaved changes that will be discarded."
                                        } else {
                                            "警告：该文件在当前标签页中有未保存的修改，删除后将一并丢弃。"
                                        }),
                                )
                            }),
                    )
                    .footer_action(
                        UiButton::new("df-cancel", tr(lang, "dialogs.cancel"), pal)
                            .tone(ButtonTone::Ghost)
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.overlay = OverlayKind::None;
                                cx.notify();
                            })),
                    )
                    .footer_action(
                        UiButton::new(
                            "df-delete",
                            if en { "Delete" } else { "删除" },
                            pal,
                        )
                        .tone(ButtonTone::Danger)
                        .on_click(cx.listener(move |wb, _, window, cx| {
                            wb.overlay = OverlayKind::None;
                            wb.confirm_delete_workspace_file(&del_path, window, cx);
                        })),
                    ),
                )
            }
            OverlayKind::PendingImages { .. } => root.child(self.render_pending_images(pal, cx)),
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
            OverlayKind::ResetDefaultsConfirm => {
                let ent_d = cx.entity();
                root.child(
                    UiDialog::new(
                        "reset-defaults-confirm",
                        tr(lang, "dialogs.reset_defaults_title"),
                        pal,
                    )
                    .width(440.0)
                    .on_dismiss(move |_, cx| {
                        ent_d.update(cx, |wb, cx| {
                            wb.overlay = OverlayKind::Settings(SettingsTab::General);
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(Palette::hsla(pal.muted))
                            .child(tr(lang, "dialogs.reset_defaults_message")),
                    )
                    .footer_action(
                        UiButton::new("rd-cancel", tr(lang, "dialogs.cancel"), pal)
                            .tone(ButtonTone::Ghost)
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.overlay = OverlayKind::Settings(SettingsTab::General);
                                cx.notify();
                            })),
                    )
                    .footer_action(
                        UiButton::new(
                            "rd-confirm",
                            tr(lang, "dialogs.reset_defaults_confirm"),
                            pal,
                        )
                        .tone(ButtonTone::Danger)
                        .on_click(cx.listener(|wb, _, window, cx| {
                            wb.restore_default_preferences(window, cx);
                        })),
                    ),
                )
            }
            OverlayKind::UpdateDialog => root.child(self.render_update_dialog(pal, vp_h, cx)),
        };

        let mut root = if let Some(base) = underlay {
            base.child(root.child(div().track_focus(&self.modal_end).tab_stop(false)))
        } else {
            root
        };

        // Use the larger side of an open floating panel for notifications.
        // Keep the search results and "Open full panel" button accessible.
        let (notice_right, notice_width) = if floating_panel && self.overlay == OverlayKind::None {
            let panel_left = sidebar_inset
                + if toc_on_right {
                    canvas_w - toc_w - 10.
                } else {
                    10.
                };
            let right_space = vp_w - panel_left - toc_w;
            if right_space >= panel_left {
                (18., right_space - 36.)
            } else {
                (vp_w - panel_left + 18., panel_left - 36.)
            }
        } else {
            (18., vp_w - 36.)
        };
        if floating_upload
            && self.overlay == OverlayKind::None
            && let Some(upload) = self.image_upload_status(pal, cx)
        {
            root = root.child(
                div()
                    .absolute()
                    .right(px(notice_right))
                    .max_w(px(notice_width))
                    .bottom(px(if zen || !self.prefs.show_status_bar {
                        12.
                    } else {
                        38.
                    }))
                    .rounded(px(RADIUS_LG))
                    .border_1()
                    .border_color(pal.floating_border())
                    .bg(rgb(pal.floating().paper))
                    .shadow_md()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(13.))
                    .child(upload),
            );
        }

        let toast = self
            .toast
            .as_ref()
            // A previous action's notification must not cover a new dialog's buttons.
            .filter(|(_, _, scope)| {
                self.overlay == OverlayKind::None || *scope == std::mem::discriminant(&self.overlay)
            })
            .map(|(tone, msg, _)| (*tone, msg.clone()))
            .or_else(|| {
                self.prefs_error.as_ref().map(|error| {
                    let message = if self.prefs.language.is_english() {
                        format!("Preferences could not be read or saved. {error}")
                    } else {
                        format!("无法读取或保存偏好设置。{error}")
                    };
                    (FeedbackTone::Error, message)
                })
            });
        if let Some((tone, msg)) = toast {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(if floating_upload && self.image_drops.has_pending() {
                        80.
                    } else {
                        36.
                    }))
                    .right(px(notice_right))
                    .child(UiToast::new(tone, msg, pal, notice_width)),
            );
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OverlayKind, SettingsTab, WELCOME_SAMPLE_EN, WELCOME_SAMPLE_ZH, Workbench,
        compute_tab_display_labels, resolve_active_toc_heading, step_escape_overlay,
    };
    use crate::i18n::{UiLanguage, tr};
    use crate::preferences::{Preferences, format_shortcut_display};
    use crate::prose_engine::ProseEngine;
    use std::path::Path;

    #[test]
    fn export_excludes_original_source_and_current_tabs_after_file_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.md");
        let other = dir.path().join("other.md");
        std::fs::write(&other, "keep").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let check = |dest: &Path| {
            super::export_overwrites_document(dest, Some(&source), std::iter::once(other.as_path()))
        };
        assert!(check(&source));
        assert!(check(&dir.path().join("sub/../other.md")));
        assert!(!check(&dir.path().join("source.html")));
    }

    #[test]
    fn directory_links_take_precedence_over_markdown_completion() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("my assets");
        let file = assets.with_extension("md");
        std::fs::write(&file, "file").unwrap();
        assert_eq!(super::resolve_link_path(assets.clone()), Some(file));
        assert!(super::resolve_link_path(dir.path().join("my assets/")).is_none());
        std::fs::create_dir(&assets).unwrap();
        let (rel, _) = super::local_link_target("./my%20assets/");
        assert_eq!(super::resolve_link_path(dir.path().join(rel)), Some(assets));
        assert!(super::resolve_link_path(dir.path().join("missing")).is_none());
    }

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
    fn format_titlebar_tab_label_strips_markdown_extensions_safely() {
        assert_eq!(
            super::format_titlebar_tab_label("安全主机-todo定制.md"),
            "安全主机-todo定制"
        );
        assert_eq!(
            super::format_titlebar_tab_label("README.MARKDOWN"),
            "README"
        );
        assert_eq!(
            super::format_titlebar_tab_label("readme.md — work"),
            "readme — work"
        );
        assert_eq!(super::format_titlebar_tab_label("notes.txt"), "notes.txt");
        assert_eq!(super::format_titlebar_tab_label(".md"), ".md");
        assert_eq!(super::format_titlebar_tab_label("中a"), "中a");
        assert_eq!(super::format_titlebar_tab_label("未命名文档"), "未命名文档");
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
        for (language, sample) in [
            (UiLanguage::ZhCn, WELCOME_SAMPLE_ZH),
            (UiLanguage::En, WELCOME_SAMPLE_EN),
        ] {
            let prefs = Preferences {
                language,
                ..Preferences::default()
            };
            let content = Workbench::welcome_content(&prefs);
            assert!(content.starts_with("# "));
            for key in ["Ctrl+N", "Ctrl+O", "Ctrl+P"] {
                if !cfg!(target_os = "macos") {
                    assert!(content.chars().take(280).collect::<String>().contains(key));
                }
            }
            assert!(content.contains(&format!("# {}\n", tr(language, "app.welcome"))));
            assert!(!content.contains('\r'));
            if !cfg!(target_os = "macos") {
                assert_eq!(content, sample.replace("\r\n", "\n"));
            }
            let mut engine = ProseEngine::from_markdown(&content);
            assert!(
                engine.load_error().is_none(),
                "{language:?} welcome sample failed to load: {:?}",
                engine.load_error()
            );
            assert!(engine.headings().len() >= 4);
            assert_eq!(engine.to_markdown(), content);
        }
    }

    #[test]
    fn welcome_samples_show_custom_shortcuts_and_template_preview_steps() {
        for language in [UiLanguage::ZhCn, UiLanguage::En] {
            let mut prefs = Preferences {
                language,
                ..Preferences::default()
            };
            prefs
                .shortcuts
                .insert("export_typst".into(), "ctrl-alt-e".into());
            prefs.shortcuts.insert("toggle_source".into(), "f11".into());
            prefs
                .shortcuts
                .insert("new_doc".into(), "ctrl-alt-n".into());
            prefs
                .shortcuts
                .insert("open_doc".into(), "ctrl-alt-y".into());
            prefs
                .shortcuts
                .insert("command_palette".into(), "ctrl-alt-p".into());
            let content = Workbench::welcome_content(&prefs);
            for binding in [
                "ctrl-alt-e",
                "f11",
                "alt-t",
                "ctrl-alt-n",
                "ctrl-alt-y",
                "ctrl-alt-p",
            ] {
                assert!(content.contains(&format!("`{}`", format_shortcut_display(binding))));
            }
            assert!(!content.contains(&format_shortcut_display("ctrl-shift-p")));
            assert!(content.contains(&tr(language, "gallery.apply")));
            assert!(content.contains(&tr(language, "export.preview_open")));
        }
    }
}
