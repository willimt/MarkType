//! 6 paired Light/Dark theme families (12 WCAG-checked palettes), custom `.toml`
//! theme loading, Windows CJK font fallback chains, and `gpui-kit` Theme sync.

use crate::export::ExportPalette;
use crate::preferences::AppearanceMode;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, FontFallbacks, FontStyle, FontWeight, Hsla, SharedString, Window, WindowAppearance, font,
    px, rgb, transparent_black,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Canonical UI border-radius scale across MarkType components.
pub const RADIUS_SM: f32 = 4.0;
pub const RADIUS_MD: f32 = 6.0;
pub const RADIUS_LG: f32 = 8.0;
pub const RADIUS_XL: f32 = 12.0;

#[inline]
pub fn mix_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let mix_ch = |shift: u32| -> u32 {
        let ca = ((a >> shift) & 0xff) as f32;
        let cb = ((b >> shift) & 0xff) as f32;
        (ca + (cb - ca) * t).round().clamp(0.0, 255.0) as u32
    };
    (mix_ch(16) << 16) | (mix_ch(8) << 8) | mix_ch(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProseFontPreset {
    #[default]
    System,
    Serif,
    Mono,
}

impl ProseFontPreset {
    pub fn from_pref(pref: &str) -> Self {
        let lower = pref.trim().to_ascii_lowercase();
        if lower == "mono"
            || lower.contains("mono")
            || lower == "consolas"
            || lower == "courier new"
        {
            Self::Mono
        } else if lower == "serif"
            || lower == "georgia"
            || lower.contains("serif")
            || lower.contains("song")
            || lower.contains("kaiti")
        {
            Self::Serif
        } else {
            Self::System
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub id: &'static str,
    pub dark: bool,
    pub paper: u32,
    pub surface: u32,
    pub hover: u32,
    pub border: u32,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
    pub selection: u32,
    pub highlight_bg: u32,
}

impl Palette {
    pub fn to_export(self) -> ExportPalette {
        ExportPalette {
            paper: self.paper,
            surface: self.surface,
            ink: self.ink,
            muted: self.muted,
            accent: self.accent,
            border: self.border,
            dark: self.dark,
        }
    }

    pub fn hsla(hex: u32) -> Hsla {
        rgb(hex).into()
    }

    pub fn hsla_alpha(hex: u32, alpha: f32) -> Hsla {
        let mut c: Hsla = rgb(hex).into();
        c.a = alpha;
        c
    }

    #[inline]
    pub const fn rail(self) -> u32 {
        self.surface
    }

    /// Outer architectural window shell color behind the sidebar and inset document sheet.
    #[inline]
    pub fn shell_frame(self) -> u32 {
        if self.dark {
            mix_rgb(self.paper, 0x000000, 0.24)
        } else {
            self.surface
        }
    }

    #[inline]
    pub const fn edge(self) -> u32 {
        self.border
    }

    #[inline]
    pub fn pressed(self) -> u32 {
        mix_rgb(self.paper, self.ink, if self.dark { 0.14 } else { 0.08 })
    }

    pub fn nav_selected_bg(self, on_rail: bool) -> u32 {
        let base = if on_rail { self.rail() } else { self.paper };
        mix_rgb(base, self.accent, if self.dark { 0.20 } else { 0.11 })
    }

    /// Small text needs enough contrast on the elevated, tinted and pressed
    /// surfaces it is actually drawn on, including in dark themes.
    pub fn quiet_text(self) -> u32 {
        mix_rgb(self.muted, self.ink, if self.dark { 0.30 } else { 0.12 })
    }

    pub fn text_on_tint(self, color: u32) -> u32 {
        mix_rgb(color, self.ink, if self.dark { 0.45 } else { 0.16 })
    }

    pub fn heading_ink(self) -> u32 {
        if self.dark {
            self.ink
        } else {
            mix_rgb(self.ink, self.paper, 0.05)
        }
    }

    pub fn prose_ink(self) -> u32 {
        if self.dark {
            mix_rgb(self.ink, self.paper, 0.08)
        } else {
            mix_rgb(self.ink, self.paper, 0.16)
        }
    }

    pub fn elevated(self) -> u32 {
        if self.dark {
            mix_rgb(self.surface, self.hover, 0.55)
        } else {
            mix_rgb(self.paper, 0xffffff, 0.85)
        }
    }

    pub fn floating(self) -> Palette {
        let surface = self.elevated();
        if self.dark {
            Palette {
                paper: surface,
                hover: mix_rgb(surface, self.ink, 0.085),
                border: mix_rgb(self.border, self.ink, 0.08),
                ..self
            }
        } else {
            Palette {
                paper: surface,
                hover: mix_rgb(surface, self.ink, 0.055),
                border: mix_rgb(self.border, self.ink, 0.04),
                ..self
            }
        }
    }

    #[inline]
    pub fn hairline_border(self) -> Hsla {
        Palette::hsla_alpha(self.border, if self.dark { 0.78 } else { 0.68 })
    }

    /// Opaque border color matching `hairline_border()` over `shell_frame()`,
    /// so connected tab vector strokes meet the paper card's 1px top border
    /// cleanly without alpha-doubling artifacts.
    #[inline]
    pub fn sheet_border_rgb(self) -> u32 {
        mix_rgb(
            self.shell_frame(),
            self.border,
            if self.dark { 0.78 } else { 0.68 },
        )
    }

    #[inline]
    pub fn floating_border(self) -> Hsla {
        Palette::hsla_alpha(self.floating().border, if self.dark { 0.86 } else { 0.78 })
    }

    pub fn on_accent(self) -> u32 {
        if self.dark { self.paper } else { 0xffffff }
    }

    pub fn accent_hover(self) -> u32 {
        if self.dark {
            mix_rgb(self.accent, 0xffffff, 0.14)
        } else {
            mix_rgb(self.accent, self.ink, 0.15)
        }
    }

    pub fn accent_pressed(self) -> u32 {
        if self.dark {
            mix_rgb(self.accent, 0xffffff, 0.24)
        } else {
            mix_rgb(self.accent, self.ink, 0.26)
        }
    }

    pub fn accent_soft_alpha(self, alpha: f32) -> Hsla {
        Hsla {
            a: alpha,
            ..rgb(self.accent).into()
        }
    }

    pub fn selection_bg(self) -> Hsla {
        self.selection_bg_focused(true)
    }

    pub fn selection_bg_focused(self, focused: bool) -> Hsla {
        let base = if self.dark { 0.28 } else { 0.18 };
        self.accent_soft_alpha(if focused { base } else { base * 0.5 })
    }

    pub fn code_bg(self, dimmed: bool) -> Hsla {
        let base = if self.dark {
            mix_rgb(self.paper, self.ink, 0.14)
        } else {
            mix_rgb(self.paper, self.ink, 0.065)
        };
        Hsla {
            a: if dimmed { 0.35 } else { 0.92 },
            ..rgb(base).into()
        }
    }

    pub fn highlight_bg_alpha(self, dimmed: bool) -> Hsla {
        Hsla {
            a: if dimmed {
                0.22
            } else if self.dark {
                0.72
            } else {
                0.74
            },
            ..rgb(self.highlight_bg).into()
        }
    }

    /// Map inline text-color swatches (or arbitrary hexes) to WCAG-readable shades
    /// for the active theme polarity.
    pub fn adapt_inline_fg(self, hex: u32) -> u32 {
        const PAIRS: [(u32, u32); 14] = [
            // Legacy light swatches -> dark equivalents
            (0x64748B, 0x94A3B8),
            (0xDC2626, 0xF87171),
            (0xEA580C, 0xFB923C),
            (0xCA8A04, 0xFACC15),
            (0x16A34A, 0x4ADE80),
            (0x2563EB, 0x60A5FA),
            (0x7C3AED, 0xA78BFA),
            // Calibrated light swatches -> dark equivalents
            (0x475569, 0x94A3B8),
            (0xC81E1E, 0xF87171),
            (0xB9380C, 0xFB923C),
            (0x8F5600, 0xFACC15),
            (0x15803D, 0x4ADE80),
            (0x1D4ED8, 0x60A5FA),
            (0x6D28D9, 0xA78BFA),
        ];
        if self.dark {
            for (light, dark) in PAIRS {
                if hex == light {
                    return dark;
                }
            }
            if relative_luminance(hex) < 0.14 {
                return mix_rgb(hex, self.ink, 0.58);
            }
        } else {
            for (light, dark) in PAIRS {
                if hex == dark {
                    return light;
                }
            }
            if relative_luminance(hex) > 0.45 {
                return mix_rgb(hex, self.ink, 0.55);
            }
        }
        hex
    }

    /// Map inline background highlight swatches (or arbitrary hexes) to dark- or
    /// light-adapted background tints that preserve text contrast.
    pub fn adapt_inline_bg(self, hex: u32, dimmed: bool) -> Hsla {
        const BG_PAIRS: [(u32, u32); 7] = [
            (0xE2E8F0, 0x334155),
            (0xFEE2E2, 0x5B2326),
            (0xFFEDD5, 0x5C3419),
            (0xFEF9C3, 0x52451A),
            (0xDCFCE7, 0x1E462D),
            (0xDBEAFE, 0x1E3A5F),
            (0xEDE9FE, 0x3B2860),
        ];
        let resolved = if self.dark {
            BG_PAIRS
                .iter()
                .find(|(light, _)| *light == hex)
                .map(|(_, dark)| *dark)
                .unwrap_or_else(|| {
                    if relative_luminance(hex) > 0.35 {
                        mix_rgb(self.paper, hex, 0.32)
                    } else {
                        hex
                    }
                })
        } else {
            BG_PAIRS
                .iter()
                .find(|(_, dark)| *dark == hex)
                .map(|(light, _)| *light)
                .unwrap_or_else(|| {
                    if relative_luminance(hex) < 0.25 {
                        mix_rgb(self.paper, hex, 0.22)
                    } else {
                        hex
                    }
                })
        };
        Hsla {
            a: if dimmed {
                0.20
            } else if self.dark {
                0.78
            } else {
                0.76
            },
            ..rgb(resolved).into()
        }
    }

    pub fn danger_hover(self) -> u32 {
        if self.dark {
            mix_rgb(self.danger, 0xffffff, 0.14)
        } else {
            mix_rgb(self.danger, self.ink, 0.14)
        }
    }

    pub fn danger_pressed(self) -> u32 {
        if self.dark {
            mix_rgb(self.danger, 0xffffff, 0.24)
        } else {
            mix_rgb(self.danger, self.ink, 0.24)
        }
    }

    pub fn info(self) -> u32 {
        if self.dark { 0x76aef2 } else { 0x2b6cb0 }
    }

    pub fn important(self) -> u32 {
        if self.dark { 0xb491ee } else { 0x6d47b0 }
    }

    pub fn apply(self, cx: &mut App) {
        self.apply_with_typography(13.0, "", "", cx);
    }

    pub fn apply_with_typography(
        self,
        ui_scale: f32,
        ui_font_pref: &str,
        code_font_pref: &str,
        cx: &mut App,
    ) {
        let mode = if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, None, cx);
        let ui_font = resolve_ui_font(ui_font_pref, cx);
        let mono_font = resolve_code_font(code_font_pref, cx);
        let floating = self.floating();
        let on_accent: Hsla = rgb(self.on_accent()).into();
        let accent_hover: Hsla = rgb(self.accent_hover()).into();
        let accent_pressed: Hsla = rgb(self.accent_pressed()).into();
        let danger: Hsla = rgb(self.danger).into();
        let danger_hover: Hsla = rgb(self.danger_hover()).into();
        let danger_pressed: Hsla = rgb(self.danger_pressed()).into();
        let scrollbar_thumb = Hsla {
            a: if self.dark { 0.26 } else { 0.20 },
            ..rgb(self.muted).into()
        };
        let scrollbar_thumb_hover = Hsla {
            a: if self.dark { 0.44 } else { 0.36 },
            ..rgb(self.muted).into()
        };

        Theme::update(cx, |t| {
            t.font_size = px((ui_scale + 1.0).clamp(13.0, 15.0));
            t.font_family = ui_font;
            t.mono_font_family = mono_font;
            t.mono_font_size = px(ui_scale.clamp(12.0, 14.5));
            t.radius = px(RADIUS_MD);
            t.radius_lg = px(RADIUS_XL);
            t.focus_ring = true;
            let c = &mut t.colors;
            c.background = rgb(self.paper).into();
            c.foreground = rgb(self.ink).into();
            c.border = rgb(self.border).into();
            c.input = self.hairline_border();
            c.window_border = rgb(self.border).into();
            c.muted = rgb(self.surface).into();
            c.muted_foreground = rgb(self.muted).into();
            c.accent = rgb(self.hover).into();
            c.accent_foreground = rgb(self.ink).into();
            c.caret = rgb(self.accent).into();
            c.ring = self.accent_soft_alpha(0.86);
            c.selection = self.selection_bg();
            c.drag_border = rgb(self.accent).into();
            c.drop_target = self.accent_soft_alpha(if self.dark { 0.16 } else { 0.10 });
            c.progress_bar = rgb(self.accent).into();
            c.skeleton = rgb(self.hover).into();

            c.title_bar = rgb(self.surface).into();
            c.title_bar_border = rgb(self.border).into();
            c.status_bar = rgb(self.paper).into();
            c.status_bar_border = rgb(self.border).into();
            c.sidebar = rgb(self.surface).into();
            c.sidebar_foreground = rgb(self.ink).into();
            c.sidebar_border = rgb(self.border).into();
            c.sidebar_accent = rgb(self.hover).into();
            c.sidebar_accent_foreground = rgb(self.ink).into();
            c.sidebar_primary = rgb(self.accent).into();
            c.sidebar_primary_foreground = on_accent;

            c.popover = rgb(floating.paper).into();
            c.popover_foreground = rgb(floating.ink).into();
            c.overlay = Hsla {
                a: if self.dark { 0.42 } else { 0.15 },
                ..rgb(0x000000).into()
            };

            c.primary = rgb(self.accent).into();
            c.primary_foreground = on_accent;
            c.primary_hover = accent_hover;
            c.primary_active = accent_pressed;
            c.button_primary = c.primary;
            c.button_primary_foreground = on_accent;
            c.button_primary_hover = accent_hover;
            c.button_primary_active = accent_pressed;

            c.button = rgb(self.paper).into();
            c.button_foreground = rgb(self.ink).into();
            c.button_hover = rgb(self.hover).into();
            c.button_active = rgb(self.pressed()).into();
            c.secondary = rgb(self.surface).into();
            c.secondary_foreground = rgb(self.ink).into();
            c.secondary_hover = rgb(self.hover).into();
            c.secondary_active = rgb(self.pressed()).into();
            c.button_secondary = c.secondary;
            c.button_secondary_foreground = c.secondary_foreground;
            c.button_secondary_hover = c.secondary_hover;
            c.button_secondary_active = c.secondary_active;

            c.danger = danger;
            c.danger_foreground = on_accent;
            c.danger_hover = danger_hover;
            c.danger_active = danger_pressed;
            c.button_danger = danger;
            c.button_danger_foreground = on_accent;
            c.button_danger_hover = danger_hover;
            c.button_danger_active = danger_pressed;

            c.link = rgb(self.accent).into();
            c.link_hover = accent_hover;
            c.link_active = accent_pressed;

            c.list = rgb(floating.paper).into();
            c.list_head = rgb(self.surface).into();
            c.list_even = rgb(self.paper).into();
            c.list_hover = rgb(floating.hover).into();
            c.list_active = self.accent_soft_alpha(if self.dark { 0.20 } else { 0.12 });
            c.list_active_border = rgb(self.accent).into();
            c.list_highlight_foreground = rgb(self.accent).into();

            c.tab = rgb(self.rail()).into();
            c.tab_bar = rgb(self.rail()).into();
            c.tab_bar_segmented = rgb(self.hover).into();
            c.tab_active = rgb(self.paper).into();
            c.tab_foreground = rgb(self.muted).into();
            c.tab_active_foreground = rgb(self.ink).into();

            c.scrollbar = transparent_black();
            c.scrollbar_thumb = scrollbar_thumb;
            c.scrollbar_thumb_hover = scrollbar_thumb_hover;

            c.group_box = rgb(self.rail()).into();
            c.group_box_foreground = rgb(self.ink).into();
            c.switch = rgb(self.edge()).into();
            c.switch_thumb = rgb(if self.dark { floating.ink } else { 0xffffff }).into();
            c.slider_bar = rgb(self.accent).into();
            c.slider_thumb = rgb(floating.paper).into();
        });
        #[cfg(target_os = "windows")]
        {
            let _ = prose_font_fallbacks_for(ProseFontPreset::Mono, cx);
            let _ = cjk_font_fallbacks(cx);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ThemeFamily {
    pub id: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub light: Palette,
    pub dark: Palette,
}

pub const THEME_FAMILIES: &[ThemeFamily] = &[
    ThemeFamily {
        id: "paper",
        name_zh: "原纸",
        name_en: "Paper",
        light: Palette {
            id: "paper-light",
            dark: false,
            paper: 0xFDFDFC,
            surface: 0xF5F5F2,
            hover: 0xECECE7,
            border: 0xE5E4DE,
            ink: 0x1C1E22,
            muted: 0x636670,
            accent: 0xB94D2B,
            accent_soft: 0xFAEDE7,
            success: 0x2F7D4C,
            warning: 0x9A6012,
            danger: 0xC63D35,
            selection: 0xF7D7CC,
            highlight_bg: 0xFEF0A5,
        },
        dark: Palette {
            id: "paper-dark",
            dark: true,
            paper: 0x16181D,
            surface: 0x1E2128,
            hover: 0x282C36,
            border: 0x2F3440,
            ink: 0xE8EBF2,
            muted: 0x929AA8,
            accent: 0xE07B59,
            accent_soft: 0x38251F,
            success: 0x4CAE73,
            warning: 0xDFA246,
            danger: 0xE46860,
            selection: 0x4A2E26,
            highlight_bg: 0x52451A,
        },
    },
    ThemeFamily {
        id: "warm",
        name_zh: "羊皮纸",
        name_en: "Parchment",
        light: Palette {
            id: "warm-light",
            dark: false,
            paper: 0xFBF8F2,
            surface: 0xF2EDE3,
            hover: 0xE8E1D4,
            border: 0xDFD7C8,
            ink: 0x26211B,
            muted: 0x746A5E,
            accent: 0xB04F29,
            accent_soft: 0xF5E6DF,
            success: 0x3A744B,
            warning: 0x945D12,
            danger: 0xBC3D35,
            selection: 0xF2D5C8,
            highlight_bg: 0xFCE9A4,
        },
        dark: Palette {
            id: "warm-dark",
            dark: true,
            paper: 0x1E1B18,
            surface: 0x27231F,
            hover: 0x312C27,
            border: 0x3C362F,
            ink: 0xEAE3D8,
            muted: 0xA49A8E,
            accent: 0xDB7F58,
            accent_soft: 0x3B2921,
            success: 0x5BA874,
            warning: 0xDDA148,
            danger: 0xDF6A61,
            selection: 0x4A3126,
            highlight_bg: 0x4E421B,
        },
    },
    ThemeFamily {
        id: "sakura",
        name_zh: "樱粉",
        name_en: "Sakura",
        light: Palette {
            id: "sakura-light",
            dark: false,
            paper: 0xFFF9FB,
            surface: 0xF9EEF2,
            hover: 0xF2E2E8,
            border: 0xE9D4DC,
            ink: 0x2A1F24,
            muted: 0x7A666F,
            accent: 0xB83E69,
            accent_soft: 0xFCE8EF,
            success: 0x3B7D58,
            warning: 0x985D15,
            danger: 0xC43B4D,
            selection: 0xF8D5E2,
            highlight_bg: 0xFDEBB0,
        },
        dark: Palette {
            id: "sakura-dark",
            dark: true,
            paper: 0x1D171A,
            surface: 0x261E22,
            hover: 0x31262B,
            border: 0x3D3036,
            ink: 0xF0E5EA,
            muted: 0xA9949E,
            accent: 0xE4769B,
            accent_soft: 0x3D232C,
            success: 0x5AB280,
            warning: 0xDDA04C,
            danger: 0xE56A78,
            selection: 0x4D2A37,
            highlight_bg: 0x4D421C,
        },
    },
    ThemeFamily {
        id: "slate",
        name_zh: "青瓷",
        name_en: "Celadon",
        light: Palette {
            id: "slate-light",
            dark: false,
            paper: 0xF8FAFA,
            surface: 0xEEF2F2,
            hover: 0xE3E9E9,
            border: 0xD4DCDD,
            ink: 0x182121,
            muted: 0x5C6B6B,
            accent: 0x366D6B,
            accent_soft: 0xE4F0EF,
            success: 0x2D7A52,
            warning: 0x945D12,
            danger: 0xC0423B,
            selection: 0xCBE1E0,
            highlight_bg: 0xFBEC9E,
        },
        dark: Palette {
            id: "slate-dark",
            dark: true,
            paper: 0x151B1C,
            surface: 0x1D2526,
            hover: 0x263032,
            border: 0x313D3F,
            ink: 0xE3ECEC,
            muted: 0x8FA3A3,
            accent: 0x56A8A5,
            accent_soft: 0x203535,
            success: 0x4FB07D,
            warning: 0xD99E44,
            danger: 0xE26D66,
            selection: 0x274241,
            highlight_bg: 0x4A431B,
        },
    },
    ThemeFamily {
        id: "forest",
        name_zh: "松林",
        name_en: "Forest",
        light: Palette {
            id: "forest-light",
            dark: false,
            paper: 0xF7FAF7,
            surface: 0xECF2EC,
            hover: 0xE0EAE0,
            border: 0xD0DDD0,
            ink: 0x19231B,
            muted: 0x5B6C5E,
            accent: 0x2F7449,
            accent_soft: 0xE3F2E8,
            success: 0x287846,
            warning: 0x945D12,
            danger: 0xBF413B,
            selection: 0xCAE4D3,
            highlight_bg: 0xFAECA1,
        },
        dark: Palette {
            id: "forest-dark",
            dark: true,
            paper: 0x141A15,
            surface: 0x1C241E,
            hover: 0x252F27,
            border: 0x303D33,
            ink: 0xE2ECE4,
            muted: 0x8DA191,
            accent: 0x54AE76,
            accent_soft: 0x1F3626,
            success: 0x54B378,
            warning: 0xD99D42,
            danger: 0xE06D67,
            selection: 0x274530,
            highlight_bg: 0x4B441C,
        },
    },
    ThemeFamily {
        id: "graphite",
        name_zh: "钴蓝",
        name_en: "Cobalt",
        light: Palette {
            id: "graphite-light",
            dark: false,
            paper: 0xFAFAFC,
            surface: 0xEFEFF4,
            hover: 0xE4E5EC,
            border: 0xD6D7E0,
            ink: 0x1C1D24,
            muted: 0x626472,
            accent: 0x4466CC,
            accent_soft: 0xE7ECFB,
            success: 0x2F7A4F,
            warning: 0x965E13,
            danger: 0xC43E3E,
            selection: 0xCFD9F7,
            highlight_bg: 0xFCECA4,
        },
        dark: Palette {
            id: "graphite-dark",
            dark: true,
            paper: 0x141519,
            surface: 0x1C1E24,
            hover: 0x252830,
            border: 0x30343F,
            ink: 0xE5E7F0,
            muted: 0x9397A8,
            accent: 0x6F8EF0,
            accent_soft: 0x242C44,
            success: 0x52B07A,
            warning: 0xDFA247,
            danger: 0xE36B6B,
            selection: 0x2B385C,
            highlight_bg: 0x4A441D,
        },
    },
];

#[derive(Clone, Debug, Deserialize)]
struct CustomPaletteToml {
    paper: Option<String>,
    surface: Option<String>,
    hover: Option<String>,
    border: Option<String>,
    ink: Option<String>,
    muted: Option<String>,
    accent: Option<String>,
    accent_soft: Option<String>,
    success: Option<String>,
    warning: Option<String>,
    danger: Option<String>,
    selection: Option<String>,
    highlight_bg: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct CustomThemeFile {
    name: Option<String>,
    light: Option<CustomPaletteToml>,
    dark: Option<CustomPaletteToml>,
}

fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() == 6 {
        u32::from_str_radix(hex, 16).ok()
    } else {
        None
    }
}

fn apply_toml_overrides(mut base: Palette, ov: &CustomPaletteToml) -> Palette {
    let mut accent_or_paper_changed = false;
    if let Some(c) = ov.paper.as_deref().and_then(parse_hex_rgb) {
        base.paper = c;
        accent_or_paper_changed = true;
    }
    if let Some(c) = ov.surface.as_deref().and_then(parse_hex_rgb) {
        base.surface = c;
    }
    if let Some(c) = ov.hover.as_deref().and_then(parse_hex_rgb) {
        base.hover = c;
    }
    if let Some(c) = ov.border.as_deref().and_then(parse_hex_rgb) {
        base.border = c;
    }
    if let Some(c) = ov.ink.as_deref().and_then(parse_hex_rgb) {
        base.ink = c;
    }
    if let Some(c) = ov.muted.as_deref().and_then(parse_hex_rgb) {
        base.muted = c;
    }
    if let Some(c) = ov.accent.as_deref().and_then(parse_hex_rgb) {
        base.accent = c;
        accent_or_paper_changed = true;
    }
    if let Some(c) = ov.accent_soft.as_deref().and_then(parse_hex_rgb) {
        base.accent_soft = c;
    } else if accent_or_paper_changed {
        base.accent_soft = mix_rgb(base.paper, base.accent, if base.dark { 0.22 } else { 0.12 });
    }
    if let Some(c) = ov.success.as_deref().and_then(parse_hex_rgb) {
        base.success = c;
    }
    if let Some(c) = ov.warning.as_deref().and_then(parse_hex_rgb) {
        base.warning = c;
    }
    if let Some(c) = ov.danger.as_deref().and_then(parse_hex_rgb) {
        base.danger = c;
    }
    if let Some(c) = ov.selection.as_deref().and_then(parse_hex_rgb) {
        base.selection = c;
    } else if accent_or_paper_changed {
        base.selection = mix_rgb(base.paper, base.accent, if base.dark { 0.30 } else { 0.20 });
    }
    if let Some(c) = ov.highlight_bg.as_deref().and_then(parse_hex_rgb) {
        base.highlight_bg = c;
    }
    base
}

pub(super) fn relative_luminance(hex: u32) -> f32 {
    fn channel(v: u32) -> f32 {
        let c = (v & 0xff) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(hex >> 16) + 0.7152 * channel(hex >> 8) + 0.0722 * channel(hex)
}

pub fn custom_themes_dir(base_dir: &Path) -> PathBuf {
    base_dir.join("themes")
}

pub fn is_valid_custom_theme_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

type CustomPaletteCache = Mutex<HashMap<(PathBuf, String, bool), Option<(String, Palette)>>>;
static CUSTOM_PALETTE_CACHE: OnceLock<CustomPaletteCache> = OnceLock::new();

pub fn invalidate_custom_theme_cache() {
    if let Some(cache) = CUSTOM_PALETTE_CACHE.get()
        && let Ok(mut guard) = cache.lock()
    {
        guard.clear();
    }
}

pub fn load_custom_palette(
    base_dir: &Path,
    family_id: &str,
    dark: bool,
) -> Option<(String, Palette)> {
    if !is_valid_custom_theme_id(family_id) {
        return None;
    }
    let key = (base_dir.to_path_buf(), family_id.to_owned(), dark);
    let cache = CUSTOM_PALETTE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&key)
    {
        return cached.clone();
    }

    let file = custom_themes_dir(base_dir).join(format!("{family_id}.toml"));
    let loaded = fs::read_to_string(file).ok().and_then(|raw| {
        let parsed: CustomThemeFile = toml::from_str(&raw).ok()?;
        let base = if dark {
            THEME_FAMILIES[0].dark
        } else {
            THEME_FAMILIES[0].light
        };
        let pal = match (dark, &parsed.dark, &parsed.light) {
            (true, Some(ov), _) => apply_toml_overrides(base, ov),
            (false, _, Some(ov)) => apply_toml_overrides(base, ov),
            _ => base,
        };
        let name = parsed.name.unwrap_or_else(|| family_id.to_owned());
        Some((name, pal))
    });

    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 128 {
            guard.clear();
        }
        guard.insert(key, loaded.clone());
    }
    loaded
}

/// Discover custom `.toml` themes under `<app_data_dir>/themes` sorted by file stem.
pub fn list_custom_themes(base_dir: &Path, dark: bool) -> Vec<(String, String, Palette)> {
    let dir = custom_themes_dir(base_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|s| s.to_str()) == Some("toml") {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned)
            } else {
                None
            }
        })
        .collect();
    ids.sort();
    ids.into_iter()
        .filter_map(|id| {
            load_custom_palette(base_dir, &id, dark).map(|(name, pal)| (id, name, pal))
        })
        .collect()
}

pub fn resolve_palette(
    family_id: &str,
    mode: AppearanceMode,
    window: &Window,
    app_data_dir: Option<&Path>,
) -> Palette {
    let want_dark = match mode {
        AppearanceMode::Light => false,
        AppearanceMode::Dark => true,
        AppearanceMode::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    if let Some(fam) = THEME_FAMILIES.iter().find(|f| f.id == family_id) {
        return if want_dark { fam.dark } else { fam.light };
    }
    if let Some(dir) = app_data_dir
        && let Some((_, custom)) = load_custom_palette(dir, family_id, want_dark)
    {
        return custom;
    }
    if want_dark {
        THEME_FAMILIES[0].dark
    } else {
        THEME_FAMILIES[0].light
    }
}

pub fn installed_fonts(cx: &App) -> &'static [String] {
    static FONTS: OnceLock<Vec<String>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut names: Vec<String> = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .filter(|n| !n.is_empty() && !n.starts_with('@'))
            .collect();
        names.sort_by_key(|a| a.to_lowercase());
        names.dedup();
        names
    })
}

pub const UI_FONT_CANDIDATES: &[&str] = &[
    "Microsoft YaHei UI",
    "Segoe UI Variable",
    "Segoe UI",
    "HarmonyOS Sans SC",
    "Noto Sans CJK SC",
    "PingFang SC",
];

pub const PROSE_FONT_CANDIDATES: &[&str] = &[
    "Segoe UI",
    "Microsoft YaHei",
    "Microsoft YaHei UI",
    "Georgia",
    "Cambria",
    "Times New Roman",
    "SimSun",
    "KaiTi",
    "FangSong",
    "Noto Serif CJK SC",
    "Source Han Sans SC",
    "Inter",
];

pub const CODE_FONT_CANDIDATES: &[&str] = &[
    "Cascadia Mono",
    "Cascadia Code",
    "JetBrains Mono",
    "Fira Code",
    "Consolas",
    "Sarasa Mono SC",
    "Courier New",
];

pub fn font_is_installed(name: &str, cx: &App) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty() && installed_fonts(cx).iter().any(|n| n == trimmed)
}

pub fn suggested_fonts(candidates: &[&str], cx: &App) -> Vec<String> {
    let installed = installed_fonts(cx);
    candidates
        .iter()
        .filter(|&&c| installed.iter().any(|n| n == c))
        .map(|&s| s.to_owned())
        .collect()
}

fn first_installed_font(candidates: &[&str], fallback: &str, cx: &App) -> SharedString {
    let installed = installed_fonts(cx);
    for &c in candidates {
        if installed.iter().any(|n| n == c) {
            return SharedString::from(c.to_owned());
        }
    }
    SharedString::from(fallback.to_owned())
}

pub fn resolve_ui_font(preferred: &str, cx: &App) -> SharedString {
    let trimmed = preferred.trim();
    if !trimmed.is_empty() && installed_fonts(cx).iter().any(|n| n == trimmed) {
        return SharedString::from(trimmed.to_owned());
    }
    first_installed_font(
        &["Microsoft YaHei UI", "Segoe UI Variable", "Segoe UI"],
        ".SystemUIFont",
        cx,
    )
}

pub fn resolve_prose_font(preferred: &str, cx: &App) -> SharedString {
    let trimmed = preferred.trim();
    if !trimmed.is_empty() && installed_fonts(cx).iter().any(|n| n == trimmed) {
        return SharedString::from(trimmed.to_owned());
    }
    first_installed_font(
        &[
            "Inter",
            "Segoe UI Variable",
            "Segoe UI",
            "Microsoft YaHei",
            "Noto Sans CJK SC",
        ],
        ".SystemUIFont",
        cx,
    )
}

pub fn resolve_code_font(preferred: &str, cx: &App) -> SharedString {
    let trimmed = preferred.trim();
    if !trimmed.is_empty() && installed_fonts(cx).iter().any(|n| n == trimmed) {
        return SharedString::from(trimmed.to_owned());
    }
    first_installed_font(
        &[
            "Cascadia Mono",
            "Cascadia Code",
            "JetBrains Mono",
            "Consolas",
            "Courier New",
        ],
        "Consolas",
        cx,
    )
}

pub fn default_prose_font(cx: &App) -> SharedString {
    if cfg!(target_os = "windows") {
        first_installed_font(
            &["Inter", "Segoe UI", "Segoe UI Variable", "Microsoft YaHei"],
            ".SystemUIFont",
            cx,
        )
    } else if cfg!(target_os = "macos") {
        ".SystemUIFont".into()
    } else {
        first_installed_font(
            &["Inter", "Noto Sans", "Ubuntu", "DejaVu Sans"],
            ".SystemUIFont",
            cx,
        )
    }
}

pub fn default_mono_font(cx: &App) -> SharedString {
    resolve_code_font("", cx)
}

pub fn default_serif_font(cx: &App) -> SharedString {
    let fallback = default_prose_font(cx);
    if cfg!(target_os = "macos") {
        first_installed_font(
            &["Songti SC", "STSong", "New York", "Georgia"],
            fallback.as_ref(),
            cx,
        )
    } else if cfg!(target_os = "windows") {
        first_installed_font(
            &[
                "Georgia",
                "Palatino Linotype",
                "Source Han Serif SC",
                "Noto Serif CJK SC",
                "STZhongsong",
                "STSong",
                "FangSong",
                "SimSun",
            ],
            fallback.as_ref(),
            cx,
        )
    } else {
        first_installed_font(
            &[
                "Noto Serif CJK SC",
                "Source Han Serif SC",
                "Noto Serif",
                "DejaVu Serif",
            ],
            fallback.as_ref(),
            cx,
        )
    }
}

pub fn default_math_font(cx: &App) -> SharedString {
    static MATH_FONT: OnceLock<SharedString> = OnceLock::new();
    MATH_FONT
        .get_or_init(|| {
            let fallback = default_serif_font(cx);
            if cfg!(target_os = "windows") {
                first_installed_font(
                    &[
                        "Cambria Math",
                        "STIX Two Math",
                        "Latin Modern Math",
                        "Times New Roman",
                        "Georgia",
                    ],
                    fallback.as_ref(),
                    cx,
                )
            } else {
                first_installed_font(
                    &[
                        "STIX Two Math",
                        "STIXGeneral",
                        "Latin Modern Math",
                        "DejaVu Serif",
                        "Noto Serif",
                    ],
                    fallback.as_ref(),
                    cx,
                )
            }
        })
        .clone()
}

pub fn resolve_prose_font_preset(
    preset: ProseFontPreset,
    explicit: &str,
    code_preferred: &str,
    cx: &App,
) -> SharedString {
    if font_is_installed(explicit, cx) {
        return SharedString::from(explicit.trim().to_owned());
    }
    match preset {
        ProseFontPreset::System => default_prose_font(cx),
        ProseFontPreset::Serif => default_serif_font(cx),
        ProseFontPreset::Mono => resolve_code_font(code_preferred, cx),
    }
}

const FALLBACK_PREWARM_WEIGHTS: [FontWeight; 4] = [
    FontWeight::NORMAL,
    FontWeight::MEDIUM,
    FontWeight::SEMIBOLD,
    FontWeight::BOLD,
];

/// Order `Italic` before `Normal` so single-face CJK fonts without a physical
/// italic file (whose DirectWrite `GetStyle()` is `Normal`) always end up
/// mapped to their upright face in GPUI's `font_id_by_identifier` cache, while
/// true italic faces (`style == DWRITE_FONT_STYLE_ITALIC`) stay cached under
/// their distinct `(postscript_name, weight, style = 2)` key.
const FALLBACK_PREWARM_STYLES: [FontStyle; 2] = [FontStyle::Italic, FontStyle::Normal];

/// Work around `gpui 0.2.2`'s Windows DirectWrite backend swapping
/// `DWRITE_FONT_STYLE_OBLIQUE (1)` and `DWRITE_FONT_STYLE_ITALIC (2)` in
/// `From<DWRITE_FONT_STYLE>` during fallback cache misses.
fn prewarm_windows_italic_fallbacks(families: &[String], cx: &App) {
    #[cfg(target_os = "windows")]
    {
        for family in families {
            for weight in FALLBACK_PREWARM_WEIGHTS {
                for style in FALLBACK_PREWARM_STYLES {
                    let mut f = font(family.clone());
                    f.weight = weight;
                    f.style = style;
                    let _ = cx.text_system().resolve_font(&f);
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (families, cx);
    }
}

pub fn prose_font_fallbacks_for(preset: ProseFontPreset, cx: &App) -> Option<FontFallbacks> {
    if cfg!(target_os = "macos") {
        return None;
    }
    static SANS_FALLBACKS: OnceLock<Option<FontFallbacks>> = OnceLock::new();
    static SERIF_FALLBACKS: OnceLock<Option<FontFallbacks>> = OnceLock::new();
    static MONO_FALLBACKS: OnceLock<Option<FontFallbacks>> = OnceLock::new();
    let slot = match preset {
        ProseFontPreset::Serif => &SERIF_FALLBACKS,
        ProseFontPreset::Mono => &MONO_FALLBACKS,
        ProseFontPreset::System => &SANS_FALLBACKS,
    };
    slot.get_or_init(|| {
        let candidates: &[&str] = match (cfg!(target_os = "windows"), preset) {
            (true, ProseFontPreset::Serif) => &[
                "Source Han Serif SC",
                "Noto Serif CJK SC",
                "STZhongsong",
                "STSong",
                "FangSong",
                "SimSun",
                "Microsoft YaHei",
            ],
            (true, ProseFontPreset::Mono) => &[
                "Sarasa Mono SC",
                "Sarasa Term SC",
                "Maple Mono NF CN",
                "Noto Sans Mono CJK SC",
                "Microsoft YaHei",
            ],
            (true, ProseFontPreset::System) => &[
                "PingFang SC",
                "HarmonyOS Sans SC",
                "MiSans",
                "Source Han Sans SC",
                "Noto Sans CJK SC",
                "Microsoft YaHei",
            ],
            (false, ProseFontPreset::Serif) => &[
                "Noto Serif CJK SC",
                "Source Han Serif SC",
                "Noto Sans CJK SC",
            ],
            (false, ProseFontPreset::Mono) => &[
                "Noto Sans Mono CJK SC",
                "Sarasa Mono SC",
                "Noto Sans CJK SC",
            ],
            (false, ProseFontPreset::System) => &[
                "Noto Sans CJK SC",
                "Source Han Sans SC",
                "WenQuanYi Micro Hei",
            ],
        };
        let installed = installed_fonts(cx);
        let list: Vec<String> = candidates
            .iter()
            .filter(|&&name| installed.iter().any(|n| n == name))
            .map(|&name| name.to_owned())
            .collect();
        if list.is_empty() {
            None
        } else {
            prewarm_windows_italic_fallbacks(&list, cx);
            Some(FontFallbacks::from_fonts(list))
        }
    })
    .clone()
}

pub fn cjk_font_fallbacks(cx: &App) -> Option<FontFallbacks> {
    static FALLBACKS: OnceLock<Option<FontFallbacks>> = OnceLock::new();
    FALLBACKS
        .get_or_init(|| {
            let installed = installed_fonts(cx);
            let candidates = [
                "Microsoft YaHei",
                "HarmonyOS Sans SC",
                "Source Han Sans SC",
                "Noto Sans CJK SC",
                "PingFang SC",
                "Segoe UI Symbol",
            ];
            let list: Vec<String> = candidates
                .iter()
                .filter(|c| installed.iter().any(|n| n == **c))
                .map(|s| (*s).to_owned())
                .collect();
            if list.is_empty() {
                None
            } else {
                prewarm_windows_italic_fallbacks(&list, cx);
                Some(FontFallbacks::from_fonts(list))
            }
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_theme_id_rejects_traversal_and_caches_valid_toml() {
        let dir = tempfile::tempdir().unwrap();
        let themes = custom_themes_dir(dir.path());
        fs::create_dir_all(&themes).unwrap();
        fs::write(dir.path().join("outside.toml"), "name = \"Leak\"").unwrap();
        fs::write(
            themes.join("ocean_1.toml"),
            "name = \"Ocean\"\n[light]\naccent = \"#123456\"\n",
        )
        .unwrap();

        assert!(!is_valid_custom_theme_id("../outside"));
        assert!(!is_valid_custom_theme_id("bad/id"));
        assert!(!is_valid_custom_theme_id("bad\\id"));
        assert!(load_custom_palette(dir.path(), "../outside", false).is_none());

        let (name, pal) = load_custom_palette(dir.path(), "ocean_1", false).unwrap();
        assert_eq!(name, "Ocean");
        assert_eq!(pal.accent, 0x123456);
        assert_ne!(
            pal.accent_soft, THEME_FAMILIES[0].light.accent_soft,
            "custom accent should recompute accent_soft instead of leaking Paper's tint"
        );
        assert_ne!(pal.selection, THEME_FAMILIES[0].light.selection);

        // Delete file to verify cached palette serves subsequent frames without disk I/O
        fs::remove_file(themes.join("ocean_1.toml")).unwrap();
        let (cached_name, cached_pal) = load_custom_palette(dir.path(), "ocean_1", false).unwrap();
        assert_eq!(cached_name, "Ocean");
        assert_eq!(cached_pal.accent, 0x123456);

        invalidate_custom_theme_cache();
        assert!(load_custom_palette(dir.path(), "ocean_1", false).is_none());
    }

    fn contrast_ratio(a: u32, b: u32) -> f32 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn small_text_stays_readable_on_composited_menu_and_filter_surfaces() {
        for family in THEME_FAMILIES {
            for base in [family.light, family.dark] {
                let fp = base.floating();
                let tint = |bg, color, dark, light| {
                    mix_rgb(bg, color, if base.dark { dark } else { light })
                };
                for background in [
                    fp.paper,
                    fp.hover,
                    fp.pressed(),
                    fp.nav_selected_bg(false),
                    tint(fp.paper, fp.accent, 0.22, 0.12),
                    tint(fp.paper, fp.ink, 0.06, 0.035),
                    tint(fp.paper, fp.danger, 0.16, 0.08),
                    tint(base.paper, base.accent, 0.24, 0.14),
                ] {
                    for color in [
                        fp.ink,
                        fp.quiet_text(),
                        fp.text_on_tint(fp.accent),
                        fp.text_on_tint(fp.danger),
                    ] {
                        let ratio = contrast_ratio(color, background);
                        assert!(
                            ratio >= 4.5,
                            "{} {color:06x}/{background:06x}: {ratio}",
                            fp.id
                        );
                    }
                }
                assert!(contrast_ratio(base.prose_ink(), base.paper) >= 4.5);
                for bg in [
                    base.paper,
                    base.hover,
                    tint(base.paper, base.accent, 0.22, 0.10),
                ] {
                    assert!(
                        contrast_ratio(base.quiet_text(), bg) >= 4.5,
                        "{} search line number",
                        base.id
                    );
                }
                for bg in [base.paper, base.surface, base.hover, fp.paper] {
                    let ring = mix_rgb(bg, base.accent, 0.86);
                    assert!(contrast_ratio(ring, bg) >= 3., "{} focus", base.id);
                }
                for bg in [
                    base.accent,
                    base.accent_hover(),
                    base.accent_pressed(),
                    base.danger,
                    base.danger_hover(),
                    base.danger_pressed(),
                ] {
                    assert!(
                        contrast_ratio(base.on_accent(), bg) >= 4.5,
                        "{} action",
                        base.id
                    );
                }
            }
        }
    }

    #[test]
    fn all_builtin_palettes_meet_wcag_aa_contrast() {
        for fam in THEME_FAMILIES {
            for pal in [fam.light, fam.dark] {
                assert!(
                    contrast_ratio(pal.ink, pal.paper) >= 4.5,
                    "{} ink/paper failed AA",
                    pal.id
                );
                assert!(
                    contrast_ratio(pal.accent, pal.paper) >= 4.5,
                    "{} accent/paper failed AA",
                    pal.id
                );
                assert!(
                    contrast_ratio(pal.on_accent(), pal.accent) >= 4.5,
                    "{} on_accent/accent failed AA",
                    pal.id
                );
                assert!(
                    contrast_ratio(pal.muted, pal.surface) >= 4.5,
                    "{} muted/surface failed AA",
                    pal.id
                );
                assert!(
                    contrast_ratio(pal.warning, pal.paper) >= 4.5,
                    "{} warning/paper failed AA",
                    pal.id
                );
            }
        }
    }

    #[test]
    fn windows_fallback_prewarm_covers_all_weights_with_italic_before_normal() {
        assert_eq!(
            FALLBACK_PREWARM_WEIGHTS,
            [
                FontWeight::NORMAL,
                FontWeight::MEDIUM,
                FontWeight::SEMIBOLD,
                FontWeight::BOLD,
            ]
        );
        assert_eq!(
            FALLBACK_PREWARM_STYLES,
            [FontStyle::Italic, FontStyle::Normal]
        );
    }
}
