//! User preferences, typography settings, and customizable shortcuts catalog.

use crate::i18n::UiLanguage;
use crate::storage::write_atomic_bytes;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LineEndingPref {
    #[default]
    Preserve,
    Lf,
    Crlf,
}

/// Inserting a new image is independent of loading URLs in an existing document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageDestination {
    #[default]
    Local,
    Ask,
    Remote,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageProvider {
    #[default]
    S3,
    TencentCos,
    AliyunOss,
}

/// Public connection details only. Credentials stay outside preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct S3Settings {
    pub provider: StorageProvider,
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub prefix: String,
    pub public_base_url: String,
}

impl Default for S3Settings {
    fn default() -> Self {
        Self {
            provider: StorageProvider::S3,
            endpoint: String::new(),
            bucket: String::new(),
            region: "auto".into(),
            prefix: "images".into(),
            public_base_url: String::new(),
        }
    }
}

pub const DEFAULT_SIDEBAR_WIDTH: f32 = 252.0;
pub const MIN_SIDEBAR_WIDTH: f32 = 180.0;
pub const MAX_SIDEBAR_WIDTH: f32 = 420.0;

pub const DEFAULT_TOC_WIDTH: f32 = 228.0;
pub const MIN_TOC_WIDTH: f32 = 168.0;
pub const MAX_TOC_WIDTH: f32 = 460.0;

pub const MAX_RECENT_WORKSPACES: usize = 20;
pub const MAX_WORKSPACE_SAVED_TABS: usize = crate::session::MAX_RECOVERY_DOCS;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceSession {
    pub path: PathBuf,
    pub open_tabs: Vec<PathBuf>,
    pub active_file: Option<PathBuf>,
    pub pinned_files: Vec<PathBuf>,
}

impl WorkspaceSession {
    fn limit_tabs(&mut self) {
        self.open_tabs.truncate(MAX_WORKSPACE_SAVED_TABS);
        // Older preferences could remember the active file outside the first 24 tabs.
        if let Some(active) = &self.active_file
            && !self
                .open_tabs
                .iter()
                .any(|p| same_workspace_path(p, active))
        {
            self.open_tabs.truncate(MAX_WORKSPACE_SAVED_TABS - 1);
            self.open_tabs.push(active.clone());
        }
    }
}

/// Normalize a workspace or file path for display and cross-session matching.
pub fn normalize_workspace_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    let raw = {
        let s = path.to_string_lossy();
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
            stripped.to_owned()
        } else {
            s.into_owned()
        }
    };
    #[cfg(not(windows))]
    let raw = path.to_string_lossy().into_owned();

    #[cfg(windows)]
    {
        let mut s = raw;
        while s.ends_with(['\\', '/']) {
            // Preserve root forms: "\", "X:\", "\\server\share\"
            if s == r"\" || s == "/" {
                break;
            }
            let bytes = s.as_bytes();
            if bytes.len() == 3 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/') {
                break;
            }
            if let Some(rest) = s.strip_prefix(r"\\") {
                let slash_count = rest.matches(['\\', '/']).count();
                if slash_count <= 1 {
                    break;
                }
            }
            s.pop();
        }
        PathBuf::from(s)
    }
    #[cfg(not(windows))]
    {
        let mut s = raw;
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
        PathBuf::from(s)
    }
}

pub fn workspace_path_key(path: &Path) -> PathBuf {
    let normalized = normalize_workspace_path(path);
    #[cfg(windows)]
    {
        let mut key = normalized.to_string_lossy().replace('/', r"\");
        key.make_ascii_lowercase();
        PathBuf::from(key)
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

pub fn same_workspace_path(a: &Path, b: &Path) -> bool {
    workspace_path_key(a) == workspace_path_key(b)
}

fn subsequence_gap_penalty(haystack: &str, needle: &str) -> Option<u32> {
    let mut h_chars = haystack.chars().enumerate();
    let mut first_pos = None;
    let mut prev_pos = 0usize;
    let mut gaps = 0usize;
    for nc in needle.chars() {
        let mut matched = None;
        for (idx, hc) in h_chars.by_ref() {
            if hc == nc {
                matched = Some(idx);
                break;
            }
        }
        let idx = matched?;
        if first_pos.is_some() {
            gaps += idx.saturating_sub(prev_pos + 1);
        } else {
            first_pos = Some(idx);
        }
        prev_pos = idx;
    }
    Some((gaps.min(180) + first_pos.unwrap_or(0).min(180)) as u32)
}

/// Score a workspace candidate against a search query (lower is better; `None` excludes it).
pub fn match_workspace_query(name: &str, display_path: &str, query: &str) -> Option<u32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let q_l = trimmed.to_lowercase();
    let name_l = name.to_lowercase();
    if name_l == q_l {
        return Some(0);
    }
    if name_l.starts_with(&q_l) {
        return Some(10 + (name_l.len().saturating_sub(q_l.len())).min(80) as u32);
    }
    if let Some(pos) = name_l.find(&q_l) {
        return Some(100 + pos.min(90) as u32);
    }
    let path_l = display_path.to_lowercase();
    if let Some(pos) = path_l.find(&q_l) {
        return Some(200 + pos.min(90) as u32);
    }
    if let Some(penalty) = subsequence_gap_penalty(&name_l, &q_l) {
        return Some(300 + penalty);
    }
    if let Some(penalty) = subsequence_gap_penalty(&path_l, &q_l) {
        return Some(500 + penalty);
    }
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TocPosition {
    Left,
    #[default]
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColumnTier {
    Narrow,
    #[default]
    Standard,
    Wide,
    Full,
}

impl ColumnTier {
    pub fn width_px(self) -> f32 {
        match self {
            Self::Narrow => 640.0,
            Self::Standard => 760.0,
            Self::Wide => 880.0,
            Self::Full => 960.0,
        }
    }

    pub fn label(self, lang: UiLanguage) -> &'static str {
        match (self, lang.is_english()) {
            (Self::Narrow, false) => "窄栏 (640)",
            (Self::Narrow, true) => "Narrow (640)",
            (Self::Standard, false) => "标准 (760)",
            (Self::Standard, true) => "Standard (760)",
            (Self::Wide, false) => "宽栏 (880)",
            (Self::Wide, true) => "Wide (880)",
            (Self::Full, false) => "通栏",
            (Self::Full, true) => "Full Width",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub language: UiLanguage,
    pub appearance: AppearanceMode,
    pub theme_family: String,
    pub ui_font: String,
    pub prose_font: String,
    pub code_font: String,
    pub font_size: f32,
    pub ui_scale: u8,
    pub line_height_x100: u16,
    pub code_size: u8,
    pub code_wrap: bool,
    pub hide_syntax_markers: bool,
    pub table_auto_width: bool,
    pub auto_pairs: bool,
    pub tab_size: u8,
    pub paragraph_focus: bool,
    pub typewriter: bool,
    pub multi_tab: bool,
    pub show_status_bar: bool,
    pub toc_auto_open: bool,
    pub toc_position: TocPosition,
    pub toc_width: f32,
    pub sidebar_width: f32,
    pub column_tier: ColumnTier,
    pub external_open_readonly: bool,
    pub auto_save: bool,
    pub allow_remote_images: bool,
    pub image_destination: ImageDestination,
    pub upload_compress: bool,
    pub upload_webp: bool,
    pub upload_max_width: u32,
    pub snippets: BTreeMap<String, String>,
    pub daily_word_goal: u32,
    pub smart_paste: bool,
    pub local_history: bool,
    pub s3: S3Settings,
    pub assets_subdir: String,
    pub line_ending: LineEndingPref,
    pub default_typst_template: String,
    pub default_show_cover: bool,
    pub default_show_toc: bool,
    pub typst_bin_path: String,
    pub auto_check_updates: bool,
    pub skipped_update_version: Option<String>,
    pub last_update_attempt_epoch: u64,
    pub last_update_check_epoch: u64,
    pub recent_workspaces: Vec<WorkspaceSession>,
    pub shortcuts: BTreeMap<String, String>,
    pub window_width: f32,
    pub window_height: f32,
    pub window_x: Option<f32>,
    pub window_y: Option<f32>,
    pub window_maximized: bool,
    pub sidebar_open: bool,
    pub toc_pinned: Option<bool>,
    pub reference_ratio: f32,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: UiLanguage::ZhCn,
            appearance: AppearanceMode::System,
            theme_family: "paper".into(),
            ui_font: String::new(),
            prose_font: String::new(),
            code_font: String::new(),
            font_size: 16.0,
            ui_scale: 13,
            line_height_x100: 168,
            code_size: 14,
            code_wrap: false,
            hide_syntax_markers: false,
            table_auto_width: true,
            auto_pairs: true,
            tab_size: 2,
            paragraph_focus: false,
            typewriter: false,
            multi_tab: true,
            show_status_bar: true,
            toc_auto_open: true,
            toc_position: TocPosition::Right,
            toc_width: DEFAULT_TOC_WIDTH,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            column_tier: ColumnTier::Standard,
            external_open_readonly: true,
            auto_save: false,
            allow_remote_images: false,
            image_destination: ImageDestination::Local,
            upload_compress: false,
            upload_webp: false,
            upload_max_width: 0,
            snippets: BTreeMap::new(),
            daily_word_goal: 0,
            smart_paste: true,
            local_history: true,
            s3: S3Settings::default(),
            assets_subdir: "assets".into(),
            line_ending: LineEndingPref::Preserve,
            default_typst_template: "tech-doc".into(),
            default_show_cover: true,
            default_show_toc: true,
            typst_bin_path: String::new(),
            auto_check_updates: true,
            skipped_update_version: None,
            last_update_attempt_epoch: 0,
            last_update_check_epoch: 0,
            recent_workspaces: Vec::new(),
            shortcuts: BTreeMap::new(),
            window_width: 1220.0,
            window_height: 800.0,
            window_x: None,
            window_y: None,
            window_maximized: false,
            sidebar_open: true,
            toc_pinned: None,
            reference_ratio: 0.46,
        }
    }
}

impl Preferences {
    pub fn clamped(mut self) -> Self {
        self.font_size = self.font_size.clamp(14.0, 24.0);
        self.ui_scale = self.ui_scale.clamp(12, 14);
        self.line_height_x100 = self.line_height_x100.clamp(135, 210);
        self.code_size = self.code_size.clamp(11, 20);
        self.tab_size = if self.tab_size >= 4 { 4 } else { 2 };
        self.toc_width = if self.toc_width.is_finite() {
            self.toc_width.clamp(MIN_TOC_WIDTH, MAX_TOC_WIDTH)
        } else {
            DEFAULT_TOC_WIDTH
        };
        self.sidebar_width = if self.sidebar_width.is_finite() {
            self.sidebar_width
                .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
        } else {
            DEFAULT_SIDEBAR_WIDTH
        };
        self.window_width = self.window_width.clamp(800.0, 3840.0);
        self.window_height = self.window_height.clamp(560.0, 2160.0);
        self.window_x = self
            .window_x
            .filter(|x| x.is_finite() && (-8000.0..=16000.0).contains(x));
        self.window_y = self
            .window_y
            .filter(|y| y.is_finite() && (-8000.0..=16000.0).contains(y));
        self.reference_ratio = if self.reference_ratio.is_finite() {
            self.reference_ratio.clamp(0.25, 0.70)
        } else {
            0.46
        };
        if self.assets_subdir.trim().is_empty() {
            self.assets_subdir = "assets".into();
        }
        self.typst_bin_path = self.typst_bin_path.trim().to_owned();
        self.daily_word_goal = self.daily_word_goal.min(100_000);
        self.skipped_update_version = self
            .skipped_update_version
            .take()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self.recent_workspaces.truncate(MAX_RECENT_WORKSPACES);
        for ws in &mut self.recent_workspaces {
            ws.limit_tabs();
        }
        self
    }

    pub fn workspace_session(&self, dir: &Path) -> Option<&WorkspaceSession> {
        self.recent_workspaces
            .iter()
            .find(|ws| same_workspace_path(&ws.path, dir))
    }

    pub fn record_workspace(&mut self, dir: &Path) -> bool {
        let normalized = normalize_workspace_path(dir);
        if let Some(pos) = self
            .recent_workspaces
            .iter()
            .position(|ws| same_workspace_path(&ws.path, &normalized))
        {
            if pos == 0 {
                return false;
            }
            let mut entry = self.recent_workspaces.remove(pos);
            entry.path = normalized;
            self.recent_workspaces.insert(0, entry);
            return true;
        }
        self.recent_workspaces.insert(
            0,
            WorkspaceSession {
                path: normalized,
                open_tabs: Vec::new(),
                active_file: None,
                pinned_files: Vec::new(),
            },
        );
        self.recent_workspaces.truncate(MAX_RECENT_WORKSPACES);
        true
    }

    pub fn save_workspace_tabs(
        &mut self,
        dir: &Path,
        open_tabs: Vec<PathBuf>,
        active_file: Option<PathBuf>,
    ) -> bool {
        let normalized_dir = normalize_workspace_path(dir);
        let mut deduped_tabs: Vec<PathBuf> = Vec::with_capacity(open_tabs.len());
        for tab_path in open_tabs {
            let norm = normalize_workspace_path(&tab_path);
            if !deduped_tabs
                .iter()
                .any(|existing| same_workspace_path(existing, &norm))
            {
                deduped_tabs.push(norm);
                if deduped_tabs.len() >= MAX_WORKSPACE_SAVED_TABS {
                    break;
                }
            }
        }
        let norm_active = active_file.map(|p| normalize_workspace_path(&p));
        let existing_pinned = self
            .recent_workspaces
            .iter()
            .find(|ws| same_workspace_path(&ws.path, &normalized_dir))
            .map(|ws| ws.pinned_files.clone())
            .unwrap_or_default();
        let mut new_entry = WorkspaceSession {
            path: normalized_dir.clone(),
            open_tabs: deduped_tabs,
            active_file: norm_active,
            pinned_files: existing_pinned,
        };
        new_entry.limit_tabs();
        if let Some(pos) = self
            .recent_workspaces
            .iter()
            .position(|ws| same_workspace_path(&ws.path, &normalized_dir))
        {
            if pos == 0 && self.recent_workspaces[0] == new_entry {
                return false;
            }
            self.recent_workspaces.remove(pos);
            self.recent_workspaces.insert(0, new_entry);
            return true;
        }
        self.recent_workspaces.insert(0, new_entry);
        self.recent_workspaces.truncate(MAX_RECENT_WORKSPACES);
        true
    }

    pub fn workspace_pinned_files(&self, dir: &Path) -> &[PathBuf] {
        self.workspace_session(dir)
            .map_or(&[], |ws| ws.pinned_files.as_slice())
    }

    pub fn toggle_workspace_pinned_file(&mut self, dir: &Path, file: &Path) -> bool {
        self.record_workspace(dir);
        let norm_file = normalize_workspace_path(file);
        let Some(ws) = self
            .recent_workspaces
            .iter_mut()
            .find(|ws| same_workspace_path(&ws.path, dir))
        else {
            return false;
        };
        if let Some(pos) = ws
            .pinned_files
            .iter()
            .position(|p| same_workspace_path(p, &norm_file))
        {
            ws.pinned_files.remove(pos);
            false
        } else {
            ws.pinned_files.push(norm_file);
            true
        }
    }

    pub fn remove_workspace_pinned_file(&mut self, file: &Path) -> bool {
        let mut changed = false;
        for ws in &mut self.recent_workspaces {
            let before = ws.pinned_files.len();
            ws.pinned_files.retain(|p| !same_workspace_path(p, file));
            changed |= ws.pinned_files.len() != before;
        }
        changed
    }

    pub fn rename_workspace_pinned_file(&mut self, old: &Path, new: &Path) -> bool {
        let norm_new = normalize_workspace_path(new);
        let mut changed = false;
        for ws in &mut self.recent_workspaces {
            let mut had_old = false;
            for p in &mut ws.pinned_files {
                if same_workspace_path(p, old) {
                    *p = norm_new.clone();
                    had_old = true;
                }
            }
            if had_old {
                let mut deduped: Vec<PathBuf> = Vec::with_capacity(ws.pinned_files.len());
                for p in ws.pinned_files.drain(..) {
                    if !deduped
                        .iter()
                        .any(|existing| same_workspace_path(existing, &p))
                    {
                        deduped.push(p);
                    }
                }
                ws.pinned_files = deduped;
                changed = true;
            }
        }
        changed
    }

    pub fn remove_workspace(&mut self, dir: &Path) -> bool {
        let before = self.recent_workspaces.len();
        self.recent_workspaces
            .retain(|ws| !same_workspace_path(&ws.path, dir));
        self.recent_workspaces.len() != before
    }

    pub fn effective_shortcut(&self, id: &str) -> Option<&str> {
        if let Some(custom) = self.shortcuts.get(id) {
            return Some(custom.as_str());
        }
        CUSTOMIZABLE_SHORTCUTS
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.default_win)
    }
}

pub fn preferences_path(base_dir: &Path) -> PathBuf {
    base_dir.join("preferences.json")
}

pub fn load_preferences(base_dir: &Path) -> Preferences {
    read_preferences(base_dir).unwrap_or_default()
}

pub fn read_preferences(base_dir: &Path) -> Result<Preferences, String> {
    let raw = match fs::read_to_string(preferences_path(base_dir)) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Preferences::default()),
        Err(err) => return Err(err.to_string()),
    };
    let mut prefs = serde_json::from_str::<Preferences>(&raw)
        .map_err(|e| e.to_string())?
        .clamped();
    prefs.shortcuts.retain(|_, v| valid_shortcut_binding(v));
    Ok(prefs)
}

// Atomic replacement changes the JSON file's identity. Lock a stable sibling
// over the entire read/merge/write operation, including between processes.
fn lock_preferences(base_dir: &Path) -> Result<fs::File, String> {
    fs::create_dir_all(base_dir).map_err(|e| e.to_string())?;
    let file = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(base_dir.join("preferences.lock"))
        .map_err(|e| e.to_string())?;
    file.lock().map_err(|e| e.to_string())?;
    Ok(file)
}

pub fn save_preferences(base_dir: &Path, prefs: &Preferences) -> Result<(), String> {
    let _guard = lock_preferences(base_dir)?;
    write_preferences(base_dir, prefs)
}

fn write_preferences(base_dir: &Path, prefs: &Preferences) -> Result<(), String> {
    let path = preferences_path(base_dir);
    let json = serde_json::to_vec_pretty(&prefs.clone().clamped()).map_err(|e| e.to_string())?;
    write_atomic_bytes(&path, &json).map_err(|e| e.to_string())
}

/// Apply only this window's edits to the latest state. A window must advance
/// its baseline to its own current values only after a successful write.
pub fn save_preference_changes(
    base_dir: &Path,
    baseline: &Preferences,
    current: &Preferences,
) -> Result<(), String> {
    if current == baseline {
        return Ok(());
    }
    let _guard = lock_preferences(base_dir)?;
    let mut latest = read_preferences(base_dir)?;
    if baseline.snippets != current.snippets {
        for key in baseline.snippets.keys() {
            if !current.snippets.contains_key(key) {
                latest.snippets.remove(key);
            }
        }
        for (key, value) in &current.snippets {
            if baseline.snippets.get(key) != Some(value) {
                latest.snippets.insert(key.clone(), value.clone());
            }
        }
    }
    if baseline.shortcuts != current.shortcuts {
        for key in baseline.shortcuts.keys() {
            if !current.shortcuts.contains_key(key) {
                latest.shortcuts.remove(key);
            }
        }
        for (key, value) in &current.shortcuts {
            if baseline.shortcuts.get(key) != Some(value) {
                latest.shortcuts.insert(key.clone(), value.clone());
            }
        }
    }
    if baseline.recent_workspaces != current.recent_workspaces {
        latest.recent_workspaces.retain(|ws| {
            baseline.workspace_session(&ws.path).is_none()
                || current.workspace_session(&ws.path).is_some()
        });
        for (index, ws) in current.recent_workspaces.iter().enumerate().rev() {
            let previous = baseline.workspace_session(&ws.path);
            if previous != Some(ws) {
                latest.save_workspace_tabs(&ws.path, ws.open_tabs.clone(), ws.active_file.clone());
            } else if index == 0 && baseline.recent_workspaces.first() != Some(ws) {
                latest.record_workspace(&ws.path);
            }
        }
    }
    // Field-level merge also covers new scalar settings added in the future.
    let as_json = |p: &Preferences| serde_json::to_value(p).map_err(|e| e.to_string());
    let before = as_json(baseline)?;
    let after = as_json(current)?;
    let mut merged = as_json(&latest)?;
    for (key, value) in after
        .as_object()
        .expect("preferences serialize as an object")
    {
        if !matches!(key.as_str(), "recent_workspaces" | "shortcuts" | "snippets")
            && before[key] != *value
        {
            merged[key] = value.clone();
        }
    }
    let prefs = serde_json::from_value(merged).map_err(|e| e.to_string())?;
    write_preferences(base_dir, &prefs)
}

/// Reserve the check before any network request. Even a failed request consumes
/// the automatic interval, and two windows cannot both claim the same interval.
pub fn reserve_update_check(base_dir: &Path, manual: bool, now: u64) -> Result<bool, String> {
    let _guard = lock_preferences(base_dir)?;
    let mut prefs = read_preferences(base_dir)?;
    let last = prefs
        .last_update_attempt_epoch
        .max(prefs.last_update_check_epoch);
    if !manual && !crate::updater::should_auto_check(prefs.auto_check_updates, last, now) {
        return Ok(false);
    }
    prefs.last_update_attempt_epoch = now;
    write_preferences(base_dir, &prefs)?;
    Ok(true)
}

#[derive(Clone, Copy, Debug)]
pub struct ShortcutSpec {
    pub id: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub default_win: &'static str,
}

pub const CUSTOMIZABLE_SHORTCUTS: &[ShortcutSpec] = &[
    ShortcutSpec {
        id: "new_doc",
        label_zh: "新建文档",
        label_en: "New Document",
        default_win: "ctrl-n",
    },
    ShortcutSpec {
        id: "open_doc",
        label_zh: "打开文件",
        label_en: "Open File",
        default_win: "ctrl-o",
    },
    ShortcutSpec {
        id: "open_folder",
        label_zh: "打开文件夹",
        label_en: "Open Folder",
        default_win: "ctrl-shift-o",
    },
    ShortcutSpec {
        id: "switch_workspace",
        label_zh: "切换工作区",
        label_en: "Switch Workspace",
        default_win: "ctrl-alt-o",
    },
    ShortcutSpec {
        id: "save_doc",
        label_zh: "保存",
        label_en: "Save",
        default_win: "ctrl-s",
    },
    ShortcutSpec {
        id: "save_as",
        label_zh: "另存为",
        label_en: "Save As",
        default_win: "ctrl-shift-s",
    },
    ShortcutSpec {
        id: "close_doc",
        label_zh: "关闭标签",
        label_en: "Close Tab",
        default_win: "ctrl-w",
    },
    ShortcutSpec {
        id: "command_palette",
        label_zh: "全局命令面板",
        label_en: "Command Palette",
        default_win: "ctrl-p",
    },
    ShortcutSpec {
        id: "toggle_sidebar",
        label_zh: "切换侧边栏",
        label_en: "Toggle Sidebar",
        default_win: "ctrl-\\",
    },
    ShortcutSpec {
        id: "find_replace",
        label_zh: "查找",
        label_en: "Find",
        default_win: "ctrl-f",
    },
    ShortcutSpec {
        id: "open_replace",
        label_zh: "打开替换",
        label_en: "Replace",
        default_win: "ctrl-h",
    },
    ShortcutSpec {
        id: "toggle_source",
        label_zh: "切换源码视图",
        label_en: "Toggle Source View",
        default_win: "ctrl-shift-m",
    },
    ShortcutSpec {
        id: "export_html",
        label_zh: "导出 HTML",
        label_en: "Export HTML",
        default_win: "ctrl-shift-e",
    },
    ShortcutSpec {
        id: "export_typst",
        label_zh: "导出 Typst PDF",
        label_en: "Export Typst PDF",
        default_win: "ctrl-shift-p",
    },
    ShortcutSpec {
        id: "settings",
        label_zh: "打开设置",
        label_en: "Settings",
        default_win: "ctrl-,",
    },
    ShortcutSpec {
        id: "shortcuts_help",
        label_zh: "快捷键速查",
        label_en: "Shortcuts Help",
        default_win: "ctrl-/",
    },
    ShortcutSpec {
        id: "paragraph_focus",
        label_zh: "段落聚焦模式",
        label_en: "Paragraph Focus",
        default_win: "f8",
    },
    ShortcutSpec {
        id: "typewriter",
        label_zh: "打字机模式",
        label_en: "Typewriter Mode",
        default_win: "f9",
    },
    ShortcutSpec {
        id: "quit",
        label_zh: "退出应用",
        label_en: "Quit",
        default_win: "ctrl-q",
    },
];

pub fn valid_shortcut_binding(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 40 || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    let mut rest = trimmed;
    let mut seen_ctrl = false;
    let mut seen_alt = false;
    let mut seen_cmd = false;
    let mut seen_shift = false;
    let mut mod_count = 0usize;

    loop {
        if let Some(next) = rest.strip_prefix("ctrl-") {
            if seen_ctrl {
                return false;
            }
            seen_ctrl = true;
            mod_count += 1;
            rest = next;
        } else if let Some(next) = rest.strip_prefix("alt-") {
            if seen_alt {
                return false;
            }
            seen_alt = true;
            mod_count += 1;
            rest = next;
        } else if let Some(next) = rest.strip_prefix("cmd-") {
            if seen_cmd {
                return false;
            }
            seen_cmd = true;
            mod_count += 1;
            rest = next;
        } else if let Some(next) = rest.strip_prefix("shift-") {
            if seen_shift {
                return false;
            }
            seen_shift = true;
            mod_count += 1;
            rest = next;
        } else {
            break;
        }
    }

    if rest.is_empty() || (rest != "-" && rest.contains('-')) {
        return false;
    }
    let is_fn = rest
        .strip_prefix('f')
        .and_then(|d| {
            if !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) {
                d.parse::<u8>().ok()
            } else {
                None
            }
        })
        .is_some_and(|n| (1..=24).contains(&n));

    mod_count > 0 || is_fn
}

/// Format a GPUI keystroke string (e.g. `"ctrl-shift-m"`, `"ctrl--"`, `"f8"`)
/// into a human-friendly keycap label (`"Ctrl+Shift+M"` or `"⇧⌘M"`).
pub fn format_shortcut_display(binding: &str) -> String {
    let is_mac = cfg!(target_os = "macos");
    let trimmed = binding.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let raw_ends_with_minus = trimmed.ends_with("--") || trimmed == "-";
    let parts: Vec<&str> = trimmed.split('-').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() && !raw_ends_with_minus {
        return trimmed.to_owned();
    }
    let mut mods = Vec::new();
    let mut key_str = if raw_ends_with_minus {
        "-".to_owned()
    } else {
        String::new()
    };
    let split_len = if raw_ends_with_minus {
        parts.len()
    } else {
        parts.len().saturating_sub(1)
    };
    for &part in &parts[..split_len] {
        match part {
            "cmd" => mods.push(if is_mac { "⌘" } else { "Super" }),
            "ctrl" => mods.push(if is_mac { "⌃" } else { "Ctrl" }),
            "alt" => mods.push(if is_mac { "⌥" } else { "Alt" }),
            "shift" => mods.push(if is_mac { "⇧" } else { "Shift" }),
            _ => {}
        }
    }
    if !raw_ends_with_minus && let Some(&last) = parts.last() {
        key_str = match last {
            "space" => "Space".into(),
            "enter" => if is_mac { "↩" } else { "Enter" }.into(),
            "tab" => if is_mac { "⇥" } else { "Tab" }.into(),
            "backspace" => if is_mac { "⌫" } else { "Backspace" }.into(),
            "delete" => if is_mac { "⌦" } else { "Del" }.into(),
            "pageup" => "PgUp".into(),
            "pagedown" => "PgDn".into(),
            "home" => "Home".into(),
            "end" => "End".into(),
            "up" => "↑".into(),
            "down" => "↓".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            other if other.len() == 1 => other.to_ascii_uppercase(),
            other if other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit()) => {
                other.to_ascii_uppercase()
            }
            other => other.to_owned(),
        };
    }
    if is_mac {
        format!("{}{key_str}", mods.join(""))
    } else if mods.is_empty() {
        key_str
    } else {
        format!("{}+{key_str}", mods.join("+"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn default_shortcuts_have_zero_duplicates() {
        let mut seen = HashSet::new();
        for spec in CUSTOMIZABLE_SHORTCUTS {
            assert!(
                seen.insert(spec.default_win),
                "Duplicate default shortcut: {}",
                spec.default_win
            );
        }
    }

    #[test]
    fn preferences_roundtrip_and_clamp_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            font_size: 40.0,
            theme_family: "sakura".into(),
            ..Default::default()
        };
        save_preferences(dir.path(), &prefs).unwrap();
        let loaded = load_preferences(dir.path());
        assert_eq!(loaded.font_size, 24.0);
        assert_eq!(loaded.theme_family, "sakura");
    }

    #[test]
    fn valid_shortcut_binding_accepts_minus_and_rejects_malformed_tokens() {
        assert!(valid_shortcut_binding("ctrl--"));
        assert!(valid_shortcut_binding("ctrl-="));
        assert!(valid_shortcut_binding("ctrl-shift-k"));
        assert!(valid_shortcut_binding("f1"));
        assert!(valid_shortcut_binding("f24"));

        assert!(!valid_shortcut_binding(""));
        assert!(!valid_shortcut_binding("ctrl-"));
        assert!(!valid_shortcut_binding("ctrl-ctrl-s"));
        assert!(!valid_shortcut_binding("ctrl-bogus-s"));
        assert!(!valid_shortcut_binding("bogus-s"));
        assert!(!valid_shortcut_binding("ctrl-bad key"));
        assert!(!valid_shortcut_binding("f0"));
        assert!(!valid_shortcut_binding("f25"));

        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Preferences::default();
        prefs.shortcuts.insert("zoom_out".into(), "ctrl--".into());
        prefs.shortcuts.insert("save".into(), "ctrl-bogus-s".into());
        save_preferences(dir.path(), &prefs).unwrap();
        let loaded = load_preferences(dir.path());
        assert_eq!(
            loaded.shortcuts.get("zoom_out").map(String::as_str),
            Some("ctrl--")
        );
        assert!(!loaded.shortcuts.contains_key("save"));
    }

    #[test]
    fn legacy_preferences_deserialize_with_new_editor_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_json = r#"{
            "language": "en",
            "appearance": "dark",
            "theme_family": "slate",
            "font_size": 18.0,
            "column_tier": "wide"
        }"#;
        fs::write(preferences_path(dir.path()), legacy_json).unwrap();
        let loaded = load_preferences(dir.path());
        assert_eq!(loaded.language, UiLanguage::En);
        assert_eq!(loaded.appearance, AppearanceMode::Dark);
        assert_eq!(loaded.theme_family, "slate");
        assert_eq!(loaded.font_size, 18.0);
        assert_eq!(loaded.column_tier, ColumnTier::Wide);
        assert_eq!(loaded.ui_scale, 13);
        assert_eq!(loaded.line_height_x100, 168);
        assert_eq!(loaded.code_size, 14);
        assert!(!loaded.code_wrap);
        assert!(!loaded.hide_syntax_markers);
        assert!(loaded.table_auto_width);
        assert!(loaded.auto_pairs);
        assert_eq!(loaded.tab_size, 2);
        assert!(!loaded.paragraph_focus);
        assert!(!loaded.typewriter);
        assert!(loaded.multi_tab);
        assert!(loaded.show_status_bar);
        assert!(loaded.toc_auto_open);
        assert_eq!(loaded.toc_position, TocPosition::Right);
        assert!((loaded.toc_width - DEFAULT_TOC_WIDTH).abs() < f32::EPSILON);
        assert!((loaded.sidebar_width - DEFAULT_SIDEBAR_WIDTH).abs() < f32::EPSILON);
        assert!(loaded.auto_check_updates);
        assert_eq!(loaded.skipped_update_version, None);
        assert_eq!(loaded.last_update_check_epoch, 0);
    }

    #[test]
    fn remote_previews_do_not_enable_uploads_in_older_preferences() {
        let prefs: Preferences = serde_json::from_str(r#"{"allow_remote_images":true}"#).unwrap();
        assert!(prefs.allow_remote_images);
        assert_eq!(prefs.image_destination, ImageDestination::Local);
        assert_eq!(prefs.s3, S3Settings::default());
    }

    #[test]
    fn image_destination_and_public_storage_settings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let s3: S3Settings = serde_json::from_str(
            r#"{
            "endpoint": "https://storage.example.org",
            "bucket": "photos",
            "public_base_url": "https://cdn.example.org",
            "access_key": "ignored",
            "secret_key": "ignored"
        }"#,
        )
        .unwrap();
        assert_eq!(s3.provider, StorageProvider::S3);
        assert_eq!(s3.region, "auto");
        assert_eq!(s3.prefix, "images");
        for (destination, key) in [
            (ImageDestination::Local, "local"),
            (ImageDestination::Ask, "ask"),
            (ImageDestination::Remote, "remote"),
        ] {
            let prefs = Preferences {
                image_destination: destination,
                s3: s3.clone(),
                ..Default::default()
            };
            save_preferences(dir.path(), &prefs).unwrap();
            let saved = fs::read_to_string(preferences_path(dir.path())).unwrap();
            assert!(!saved.contains("ignored"));
            let data: serde_json::Value = serde_json::from_str(&saved).unwrap();
            assert_eq!(data["image_destination"], key);
            assert_eq!(data["s3"].as_object().unwrap().len(), 6);
            let loaded = read_preferences(dir.path()).unwrap();
            assert_eq!(loaded.image_destination, destination);
            assert_eq!(loaded.s3, s3);
            assert!(!loaded.allow_remote_images);
        }
    }

    #[test]
    fn storage_provider_roundtrips_without_an_explicit_endpoint() {
        for (provider, name, region) in [
            (StorageProvider::TencentCos, "tencent-cos", "ap-guangzhou"),
            (StorageProvider::AliyunOss, "aliyun-oss", "cn-hangzhou"),
        ] {
            let settings = S3Settings {
                provider,
                region: region.into(),
                ..Default::default()
            };
            let json = serde_json::to_value(&settings).unwrap();
            assert_eq!(json["provider"], name);
            assert_eq!(
                serde_json::from_value::<S3Settings>(json).unwrap(),
                settings
            );
        }
    }

    #[test]
    fn update_preferences_roundtrip_and_trim() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            auto_check_updates: false,
            skipped_update_version: Some("  0.2.0  ".into()),
            last_update_check_epoch: 1_700_000_000,
            ..Default::default()
        };
        save_preferences(dir.path(), &prefs).unwrap();
        let loaded = load_preferences(dir.path());
        assert!(!loaded.auto_check_updates);
        assert_eq!(loaded.skipped_update_version.as_deref(), Some("0.2.0"));
        assert_eq!(loaded.last_update_check_epoch, 1_700_000_000);

        let blank_skip = Preferences {
            skipped_update_version: Some("   ".into()),
            ..Default::default()
        };
        save_preferences(dir.path(), &blank_skip).unwrap();
        let loaded_blank = load_preferences(dir.path());
        assert_eq!(loaded_blank.skipped_update_version, None);
    }

    #[test]
    fn editor_preferences_roundtrip_and_clamp() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            ui_scale: 99,
            line_height_x100: 999,
            code_size: 4,
            code_wrap: true,
            hide_syntax_markers: true,
            tab_size: 8,
            table_auto_width: false,
            auto_pairs: false,
            paragraph_focus: true,
            typewriter: true,
            multi_tab: false,
            show_status_bar: false,
            toc_auto_open: false,
            toc_position: TocPosition::Left,
            toc_width: 999.0,
            sidebar_width: 999.0,
            ..Default::default()
        };
        save_preferences(dir.path(), &prefs).unwrap();
        let loaded = load_preferences(dir.path());
        assert_eq!(loaded.ui_scale, 14);
        assert_eq!(loaded.line_height_x100, 210);
        assert_eq!(loaded.code_size, 11);
        assert!(loaded.code_wrap);
        assert!(loaded.hide_syntax_markers);
        assert_eq!(loaded.tab_size, 4);
        assert!(!loaded.table_auto_width);
        assert!(!loaded.auto_pairs);
        assert!(loaded.paragraph_focus);
        assert!(loaded.typewriter);
        assert!(!loaded.multi_tab);
        assert!(!loaded.show_status_bar);
        assert!(!loaded.toc_auto_open);
        assert_eq!(loaded.toc_position, TocPosition::Left);
        assert!((loaded.toc_width - MAX_TOC_WIDTH).abs() < f32::EPSILON);
        assert!((loaded.sidebar_width - MAX_SIDEBAR_WIDTH).abs() < f32::EPSILON);

        let too_narrow = Preferences {
            toc_width: 50.0,
            sidebar_width: 50.0,
            ..Default::default()
        }
        .clamped();
        assert!((too_narrow.toc_width - MIN_TOC_WIDTH).abs() < f32::EPSILON);
        assert!((too_narrow.sidebar_width - MIN_SIDEBAR_WIDTH).abs() < f32::EPSILON);

        let non_finite = Preferences {
            toc_width: f32::NAN,
            sidebar_width: f32::NAN,
            ..Default::default()
        }
        .clamped();
        assert!((non_finite.toc_width - DEFAULT_TOC_WIDTH).abs() < f32::EPSILON);
        assert!((non_finite.sidebar_width - DEFAULT_SIDEBAR_WIDTH).abs() < f32::EPSILON);
    }

    #[test]
    fn format_shortcut_display_formats_win_and_special_keys() {
        if !cfg!(target_os = "macos") {
            assert_eq!(format_shortcut_display("ctrl-shift-m"), "Ctrl+Shift+M");
            assert_eq!(format_shortcut_display("ctrl--"), "Ctrl+-");
            assert_eq!(format_shortcut_display("f8"), "F8");
            assert_eq!(format_shortcut_display("ctrl-,"), "Ctrl+,");
        }
    }

    #[test]
    fn workspaces_keep_the_active_tab_at_capacity_and_repair_legacy_sessions() {
        let root = Path::new("project");
        let dir = tempfile::tempdir().unwrap();
        for count in [25, 100, 101] {
            let tabs: Vec<_> = (0..count)
                .map(|i| root.join(format!("file{i}.md")))
                .collect();
            let active = tabs.last().cloned();
            let mut prefs = Preferences::default();
            prefs.save_workspace_tabs(root, tabs.clone(), active.clone());
            save_preferences(dir.path(), &prefs).unwrap();
            let saved = load_preferences(dir.path());
            let ws = saved.workspace_session(root).unwrap();
            assert_eq!(ws.open_tabs.len(), count.min(MAX_WORKSPACE_SAVED_TABS));
            assert_eq!(ws.open_tabs.last(), active.as_ref());
            assert_eq!(ws.active_file, active);
            if count == 25 {
                prefs.recent_workspaces[0].open_tabs.truncate(24);
                fs::write(
                    preferences_path(dir.path()),
                    serde_json::to_vec(&prefs).unwrap(),
                )
                .unwrap();
                assert_eq!(
                    load_preferences(dir.path()).recent_workspaces[0].open_tabs,
                    tabs
                );
            }
        }
    }

    #[test]
    fn stale_window_close_preserves_external_settings_and_per_key_edits() {
        let dir = tempfile::tempdir().unwrap();
        let mut baseline = Preferences::default();
        baseline.shortcuts.insert("new_doc".into(), "ctrl-1".into());
        baseline.record_workspace(Path::new("old"));
        save_preferences(dir.path(), &baseline).unwrap();
        let mut a = baseline.clone();
        let mut b = baseline.clone();
        a.shortcuts.remove("new_doc");
        a.shortcuts.insert("open_doc".into(), "ctrl-2".into());
        a.theme_family = "sakura".into();
        a.record_workspace(Path::new("project-a"));
        b.window_width = 975.0;
        b.shortcuts.insert("save".into(), "ctrl-3".into());
        b.record_workspace(Path::new("project-b"));
        save_preference_changes(dir.path(), &baseline, &a).unwrap();
        save_preference_changes(dir.path(), &baseline, &b).unwrap();
        let saved = read_preferences(dir.path()).unwrap();
        assert_eq!(saved.theme_family, "sakura");
        assert_eq!(saved.window_width, 975.0);
        assert!(!saved.shortcuts.contains_key("new_doc"));
        assert_eq!(saved.shortcuts["open_doc"], "ctrl-2");
        assert_eq!(saved.shortcuts["save"], "ctrl-3");
        assert!(saved.workspace_session(Path::new("project-a")).is_some());
        assert_eq!(saved.recent_workspaces[0].path, Path::new("project-b"));
    }

    #[test]
    fn invalid_preferences_are_reported_and_left_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = preferences_path(dir.path());
        fs::write(&path, "broken JSON").unwrap();
        let a = Preferences::default();
        let mut b = a.clone();
        b.tab_size = 4;
        assert!(read_preferences(dir.path()).is_err());
        assert!(save_preference_changes(dir.path(), &a, &b).is_err());
        assert!(reserve_update_check(dir.path(), false, 1000).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "broken JSON");
    }

    #[test]
    fn concurrent_update_attempts_share_backoff_even_after_failure() {
        use crate::updater::AUTO_CHECK_INTERVAL_SECS;
        let dir = tempfile::tempdir().unwrap();
        let now = 1_700_000_000;
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let attempt = || {
                barrier.wait();
                reserve_update_check(dir.path(), false, now).unwrap()
            };
            let first = scope.spawn(attempt);
            let second = scope.spawn(attempt);
            assert_ne!(first.join().unwrap(), second.join().unwrap());
        });
        let prefs = read_preferences(dir.path()).unwrap();
        assert_eq!(prefs.last_update_attempt_epoch, now);
        assert_eq!(prefs.last_update_check_epoch, 0);
        assert!(
            !reserve_update_check(dir.path(), false, now + AUTO_CHECK_INTERVAL_SECS - 1).unwrap()
        );
        assert!(reserve_update_check(dir.path(), false, now + AUTO_CHECK_INTERVAL_SECS).unwrap());
        let prefs = Preferences {
            auto_check_updates: false,
            ..Default::default()
        };
        save_preferences(dir.path(), &prefs).unwrap();
        assert!(!reserve_update_check(dir.path(), false, now).unwrap());
        assert!(reserve_update_check(dir.path(), true, now).unwrap());
    }

    #[test]
    fn workspace_history_records_promotes_saves_tabs_and_removes() {
        let mut prefs = Preferences::default();
        let ws_a = Path::new(if cfg!(windows) {
            r"D:\Work\Alpha"
        } else {
            "/work/alpha"
        });
        let ws_b = Path::new(if cfg!(windows) {
            r"D:\Work\Beta"
        } else {
            "/work/beta"
        });
        let tab1 = ws_a.join("README.md");
        let tab2 = ws_a.join("notes.md");

        assert!(prefs.record_workspace(ws_a));
        assert!(!prefs.record_workspace(ws_a));
        assert!(prefs.save_workspace_tabs(
            ws_a,
            vec![tab1.clone(), tab1.clone(), tab2.clone()],
            Some(tab2.clone()),
        ));
        // Saving identical state again reports unchanged (avoids redundant disk writes).
        assert!(!prefs.save_workspace_tabs(
            ws_a,
            vec![tab1.clone(), tab2.clone()],
            Some(tab2.clone()),
        ));

        assert!(prefs.record_workspace(ws_b));
        assert_eq!(prefs.recent_workspaces.len(), 2);
        assert!(same_workspace_path(&prefs.recent_workspaces[0].path, ws_b));

        // Promoting Alpha preserves its remembered open tabs and active file.
        assert!(prefs.record_workspace(ws_a));
        assert!(same_workspace_path(&prefs.recent_workspaces[0].path, ws_a));
        let alpha_session = prefs.workspace_session(ws_a).unwrap();
        assert_eq!(alpha_session.open_tabs.len(), 2);
        assert_eq!(alpha_session.active_file.as_ref(), Some(&tab2));

        #[cfg(windows)]
        {
            let ws_a_mixed = Path::new(r"\\?\d:\work\alpha\");
            assert!(same_workspace_path(ws_a, ws_a_mixed));
            assert!(!prefs.record_workspace(ws_a_mixed));
        }

        // Enforce MAX_RECENT_WORKSPACES cap.
        for i in 0..(MAX_RECENT_WORKSPACES + 5) {
            let p = PathBuf::from(if cfg!(windows) {
                format!(r"D:\Work\Proj{i}")
            } else {
                format!("/work/proj{i}")
            });
            prefs.record_workspace(&p);
        }
        assert_eq!(prefs.recent_workspaces.len(), MAX_RECENT_WORKSPACES);

        assert!(
            prefs.remove_workspace(ws_b) || prefs.recent_workspaces.len() == MAX_RECENT_WORKSPACES
        );
        assert!(prefs.record_workspace(ws_b));
        assert!(prefs.remove_workspace(ws_b));
        assert!(prefs.workspace_session(ws_b).is_none());
    }

    #[test]
    fn workspace_query_scoring_prefers_name_over_path_and_supports_fuzzy() {
        assert_eq!(
            match_workspace_query("MarkType", r"D:\GitProject\MarkType", "  "),
            Some(0)
        );
        let exact =
            match_workspace_query("MarkType", r"D:\GitProject\MarkType", "marktype").unwrap();
        let prefix = match_workspace_query("MarkType", r"D:\GitProject\MarkType", "mark").unwrap();
        let substr_name =
            match_workspace_query("MarkType", r"D:\GitProject\MarkType", "type").unwrap();
        let substr_path =
            match_workspace_query("MarkType", r"D:\GitProject\MarkType", "gitproject").unwrap();
        let fuzzy_name =
            match_workspace_query("MarkType", r"D:\GitProject\MarkType", "mt").unwrap();
        assert!(exact < prefix);
        assert!(prefix < substr_name);
        assert!(substr_name < substr_path);
        assert!(substr_path < fuzzy_name);
        assert_eq!(
            match_workspace_query("MarkType", r"D:\GitProject\MarkType", "zzz"),
            None
        );
    }

    #[test]
    fn session_layout_fields_default_for_legacy_json_and_clamp_cleanly() {
        let legacy: Preferences = serde_json::from_str(r#"{"font_size":18}"#).unwrap();
        assert_eq!(legacy.window_x, None);
        assert_eq!(legacy.window_y, None);
        assert!(!legacy.window_maximized);
        assert!(legacy.sidebar_open);
        assert_eq!(legacy.toc_pinned, None);
        assert!((legacy.reference_ratio - 0.46).abs() < 1e-6);

        let crazy = Preferences {
            window_x: Some(f32::NAN),
            window_y: Some(99999.0),
            reference_ratio: 0.95,
            ..Preferences::default()
        }
        .clamped();
        assert_eq!(crazy.window_x, None);
        assert_eq!(crazy.window_y, None);
        assert!((crazy.reference_ratio - 0.70).abs() < 1e-6);
    }

    #[test]
    fn auto_save_defaults_false_and_round_trips() {
        assert!(!Preferences::default().auto_save);
        let legacy: Preferences = serde_json::from_str(r#"{"font_size":16}"#).unwrap();
        assert!(!legacy.auto_save);

        let enabled = Preferences {
            auto_save: true,
            ..Preferences::default()
        };
        let json = serde_json::to_string(&enabled).unwrap();
        let decoded: Preferences = serde_json::from_str(&json).unwrap();
        assert!(decoded.auto_save);
    }

    #[test]
    fn workspace_pinned_files_toggle_preserve_rename_and_remove() {
        let mut prefs = Preferences::default();
        let root = Path::new("D:/notes");
        let a = Path::new("D:/notes/a.md");
        let b = Path::new("D:/notes/sub/b.md");
        let c = Path::new("D:/notes/c.md");

        assert!(prefs.toggle_workspace_pinned_file(root, b));
        assert!(prefs.toggle_workspace_pinned_file(root, a));
        assert_eq!(prefs.workspace_pinned_files(root).len(), 2);

        // Saving open tabs must preserve pinned_files.
        prefs.save_workspace_tabs(root, vec![a.to_path_buf()], Some(a.to_path_buf()));
        assert_eq!(prefs.workspace_pinned_files(root).len(), 2);

        // Renaming b -> c updates pin entry without duplicates.
        assert!(prefs.rename_workspace_pinned_file(b, c));
        assert!(
            prefs
                .workspace_pinned_files(root)
                .iter()
                .any(|p| same_workspace_path(p, c))
        );
        assert!(
            !prefs
                .workspace_pinned_files(root)
                .iter()
                .any(|p| same_workspace_path(p, b))
        );

        // Toggling off and removing both work cleanly.
        assert!(!prefs.toggle_workspace_pinned_file(root, a));
        assert!(prefs.remove_workspace_pinned_file(c));
        assert!(prefs.workspace_pinned_files(root).is_empty());

        // Legacy workspace session JSON without pinned_files deserializes cleanly.
        let legacy: WorkspaceSession = serde_json::from_str(r#"{"path":"D:/notes"}"#).unwrap();
        assert!(legacy.pinned_files.is_empty());
    }
}
