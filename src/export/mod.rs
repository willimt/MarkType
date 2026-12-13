//! Publishing exports: standalone HTML5 and Typst -> PDF pipeline.

use std::fs;
use std::path::{Path, PathBuf};

pub mod html;
pub mod typst;

pub type HighlightHook<'a> = &'a dyn Fn(&str, &str) -> String;
pub type MermaidHook<'a> = &'a dyn Fn(&str) -> Option<String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportPalette {
    pub paper: u32,
    pub surface: u32,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
    pub border: u32,
    pub dark: bool,
}

impl Default for ExportPalette {
    fn default() -> Self {
        Self {
            paper: 0xFFFFFF,
            surface: 0xF5F6F8,
            ink: 0x1E2024,
            muted: 0x666D76,
            accent: 0xD16441,
            border: 0xE2E5EA,
            dark: false,
        }
    }
}

pub fn hex_color(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0x00FF_FFFF)
}

/// Percent-decode UTF-8 `%XX` sequences in a Markdown asset URL while preserving invalid escapes.
pub fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Resolve a local Markdown image link strictly within `base_dir` (or unsaved assets dir when `None`).
pub fn resolve_confined_local_image(raw_url: &str, base_dir: Option<&Path>) -> Option<PathBuf> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || lower.starts_with("file:")
    {
        return None;
    }
    let clean = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let decoded = percent_decode_path(clean);
    let rel_path = Path::new(&decoded);
    if rel_path.is_absolute() {
        return None;
    }

    let base = base_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(crate::storage::unsaved_assets_base_dir);
    let canon_base = fs::canonicalize(&base).ok()?;
    let candidate = base.join(rel_path);
    let canon_target = fs::canonicalize(&candidate).ok()?;
    if !canon_target.starts_with(&canon_base) || !canon_target.is_file() {
        return None;
    }
    Some(canon_target)
}
