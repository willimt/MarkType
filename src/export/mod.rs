//! Publishing exports: standalone HTML5 and Typst -> PDF pipeline.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub mod html;
pub(crate) mod raw_html;
pub mod typst;

pub type HighlightHook<'a> = &'a dyn Fn(&str, &str) -> String;
pub type MermaidHook<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Both output formats need the optional radical degree *before* reading the
/// radicand. Keep the original slice so the usual math converter handles it.
fn root_degree<'a>(chars: &'a [char], pos: &mut usize) -> Option<&'a [char]> {
    let start = *pos
        + chars[*pos..]
            .iter()
            .take_while(|c| c.is_whitespace())
            .count();
    if chars.get(start) != Some(&'[') {
        return None;
    }
    let mut depth = 0;
    let mut escaped = false;
    for (i, ch) in chars.iter().enumerate().skip(start + 1) {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' if depth == 0 => {
                *pos = i + 1;
                let index = &chars[start + 1..i];
                return index.iter().any(|c| !c.is_whitespace()).then_some(index);
            }
            ']' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Visit ordinary and highlighted runs without parsing code or raw HTML as
/// Markdown. Each renderer still escapes the text for its own output language.
fn highlight_runs(mut text: &str, mut emit: impl FnMut(&str, bool)) {
    while let Some((before, rest)) = text.split_once("==") {
        emit(before, false);
        if let Some((inner, after)) = rest.split_once("==")
            && !inner.is_empty()
            && !inner.starts_with(char::is_whitespace)
            && !inner.ends_with(char::is_whitespace)
            && !inner.contains(['\n', '='])
        {
            emit(inner, true);
            text = after;
        } else {
            emit("==", false);
            text = rest;
        }
    }
    emit(text, false);
}

/// Only carry the image fields the editor understands into the exporters.
/// Never copy arbitrary HTML or attributes into the generated document.
#[derive(Default)]
struct ExportImage {
    src: String,
    alt: String,
    title: Option<String>,
    width: Option<u64>,
    align: Option<String>,
}

impl ExportImage {
    fn from_html(html: &str) -> Option<Self> {
        let mut attrs = crate::rich_editor::formats::markdown::parse_html_image(html)?;
        let width = attrs.get("width").and_then(serde_json::Value::as_u64);
        let mut take = |key: &str| {
            attrs
                .remove(key)
                .and_then(|v| v.as_str().map(str::to_owned))
        };
        Some(Self {
            src: take("src")?,
            alt: take("alt").unwrap_or_default(),
            title: take("title"),
            width: width.filter(|w| *w > 0),
            // The editor omits the attribute for left-aligned images.
            align: Some(take("align").unwrap_or_else(|| "left".to_owned())),
        })
    }
}

#[derive(Default)]
struct Footnotes {
    ids: HashMap<String, usize>,
    notes: Vec<Footnote>,
    definitions: Vec<(usize, usize)>,
}

struct Footnote {
    label: String,
    body: String,
    references: usize,
}

impl Footnotes {
    fn index(&mut self, label: &str) -> usize {
        *self.ids.entry(label.to_lowercase()).or_insert_with(|| {
            let i = self.notes.len();
            self.notes.push(Footnote {
                label: label.to_owned(),
                body: String::new(),
                references: 0,
            });
            i
        })
    }

    /// Use numeric identifiers so user labels never become HTML IDs or Typst code.
    fn reference(&mut self, label: &str) -> (usize, usize) {
        let i = self.index(label);
        self.notes[i].references += 1;
        (i + 1, self.notes[i].references)
    }

    // Reuse the normal event renderer for paragraphs, links, images and math in notes.
    fn begin(&mut self, label: &str, offset: usize) {
        let i = self.index(label);
        self.definitions.push((i, offset));
    }

    fn finish(&mut self, output: &mut String) {
        if let Some((i, offset)) = self.definitions.pop() {
            self.notes[i].body.push_str(&output[offset..]);
            output.truncate(offset);
        }
    }
}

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
