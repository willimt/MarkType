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

pub const DEFAULT_TOC_WIDTH: f32 = 228.0;
pub const MIN_TOC_WIDTH: f32 = 168.0;
pub const MAX_TOC_WIDTH: f32 = 460.0;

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
    pub table_auto_width: bool,
    pub auto_pairs: bool,
    pub tab_size: u8,
    pub paragraph_focus: bool,
    pub typewriter: bool,
    pub multi_tab: bool,
    pub toc_auto_open: bool,
    pub toc_position: TocPosition,
    pub toc_width: f32,
    pub column_tier: ColumnTier,
    pub external_open_readonly: bool,
    pub allow_remote_images: bool,
    pub assets_subdir: String,
    pub line_ending: LineEndingPref,
    pub default_typst_template: String,
    pub default_show_cover: bool,
    pub default_show_toc: bool,
    pub auto_check_updates: bool,
    pub skipped_update_version: Option<String>,
    pub last_update_check_epoch: u64,
    pub shortcuts: BTreeMap<String, String>,
    pub window_width: f32,
    pub window_height: f32,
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
            table_auto_width: true,
            auto_pairs: true,
            tab_size: 2,
            paragraph_focus: false,
            typewriter: false,
            multi_tab: true,
            toc_auto_open: true,
            toc_position: TocPosition::Right,
            toc_width: DEFAULT_TOC_WIDTH,
            column_tier: ColumnTier::Standard,
            external_open_readonly: true,
            allow_remote_images: false,
            assets_subdir: "assets".into(),
            line_ending: LineEndingPref::Preserve,
            default_typst_template: "tech-doc".into(),
            default_show_cover: true,
            default_show_toc: true,
            auto_check_updates: true,
            skipped_update_version: None,
            last_update_check_epoch: 0,
            shortcuts: BTreeMap::new(),
            window_width: 1220.0,
            window_height: 800.0,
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
        self.window_width = self.window_width.clamp(800.0, 3840.0);
        self.window_height = self.window_height.clamp(560.0, 2160.0);
        if self.assets_subdir.trim().is_empty() {
            self.assets_subdir = "assets".into();
        }
        self.skipped_update_version = self
            .skipped_update_version
            .take()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self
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
    let path = preferences_path(base_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return Preferences::default();
    };
    let mut prefs = serde_json::from_str::<Preferences>(&raw)
        .unwrap_or_default()
        .clamped();
    prefs.shortcuts.retain(|_, v| valid_shortcut_binding(v));
    prefs
}

pub fn save_preferences(base_dir: &Path, prefs: &Preferences) -> Result<(), String> {
    let path = preferences_path(base_dir);
    let json = serde_json::to_vec_pretty(&prefs.clone().clamped()).map_err(|e| e.to_string())?;
    write_atomic_bytes(&path, &json).map_err(|e| e.to_string())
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
        assert!(loaded.table_auto_width);
        assert!(loaded.auto_pairs);
        assert_eq!(loaded.tab_size, 2);
        assert!(!loaded.paragraph_focus);
        assert!(!loaded.typewriter);
        assert!(loaded.multi_tab);
        assert!(loaded.toc_auto_open);
        assert_eq!(loaded.toc_position, TocPosition::Right);
        assert!((loaded.toc_width - DEFAULT_TOC_WIDTH).abs() < f32::EPSILON);
        assert!(loaded.auto_check_updates);
        assert_eq!(loaded.skipped_update_version, None);
        assert_eq!(loaded.last_update_check_epoch, 0);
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
            tab_size: 8,
            table_auto_width: false,
            auto_pairs: false,
            paragraph_focus: true,
            typewriter: true,
            multi_tab: false,
            toc_auto_open: false,
            toc_position: TocPosition::Left,
            toc_width: 999.0,
            ..Default::default()
        };
        save_preferences(dir.path(), &prefs).unwrap();
        let loaded = load_preferences(dir.path());
        assert_eq!(loaded.ui_scale, 14);
        assert_eq!(loaded.line_height_x100, 210);
        assert_eq!(loaded.code_size, 11);
        assert_eq!(loaded.tab_size, 4);
        assert!(!loaded.table_auto_width);
        assert!(!loaded.auto_pairs);
        assert!(loaded.paragraph_focus);
        assert!(loaded.typewriter);
        assert!(!loaded.multi_tab);
        assert!(!loaded.toc_auto_open);
        assert_eq!(loaded.toc_position, TocPosition::Left);
        assert!((loaded.toc_width - MAX_TOC_WIDTH).abs() < f32::EPSILON);

        let too_narrow = Preferences {
            toc_width: 50.0,
            ..Default::default()
        }
        .clamped();
        assert!((too_narrow.toc_width - MIN_TOC_WIDTH).abs() < f32::EPSILON);

        let non_finite = Preferences {
            toc_width: f32::NAN,
            ..Default::default()
        }
        .clamped();
        assert!((non_finite.toc_width - DEFAULT_TOC_WIDTH).abs() < f32::EPSILON);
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
}
