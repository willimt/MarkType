//! `syntect` syntax highlighting for code cards and HTML export.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Style, Theme, ThemeSet};
use syntect::html::highlighted_html_for_string;
use syntect::parsing::{SyntaxReference, SyntaxSet};

struct SyntaxResources {
    ss: SyntaxSet,
    light: Theme,
    dark: Theme,
}

fn resources() -> &'static SyntaxResources {
    static RES: OnceLock<SyntaxResources> = OnceLock::new();
    RES.get_or_init(|| {
        let ss = SyntaxSet::load_defaults_newlines();
        let ts = ThemeSet::load_defaults();
        let light = ts
            .themes
            .get("InspiredGitHub")
            .or_else(|| ts.themes.values().next())
            .cloned()
            .unwrap_or_default();
        let dark = ts
            .themes
            .get("base16-ocean.dark")
            .or_else(|| ts.themes.values().next())
            .cloned()
            .unwrap_or_default();
        SyntaxResources { ss, light, dark }
    })
}

fn find_syntax<'a>(ss: &'a SyntaxSet, lang: &str) -> &'a SyntaxReference {
    let trimmed = lang.trim();
    if trimmed.is_empty() {
        return ss.find_syntax_plain_text();
    }
    ss.find_syntax_by_token(trimmed)
        .or_else(|| ss.find_syntax_by_name(trimmed))
        .unwrap_or_else(|| ss.find_syntax_plain_text())
}

#[derive(Hash, PartialEq, Eq)]
struct HighlightCacheKey {
    lang: String,
    dark: bool,
    code: String,
}

type HighlightedLines = Vec<Vec<(Range<usize>, u32)>>;

fn hl_cache() -> &'static Mutex<HashMap<HighlightCacheKey, HighlightedLines>> {
    static CACHE: OnceLock<Mutex<HashMap<HighlightCacheKey, HighlightedLines>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn highlight_lines_rgb(lang: &str, code: &str, dark: bool) -> HighlightedLines {
    let key = HighlightCacheKey {
        lang: lang.trim().to_ascii_lowercase(),
        dark,
        code: code.to_owned(),
    };
    if let Ok(guard) = hl_cache().lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit.clone();
    }

    let res = resources();
    let syntax = find_syntax(&res.ss, lang);
    let theme = if dark { &res.dark } else { &res.light };
    let mut hl = HighlightLines::new(syntax, theme);
    let mut out = Vec::new();
    for line in code.lines() {
        let mut line_spans = Vec::new();
        let mut offset = 0usize;
        if let Ok(ranges) = hl.highlight_line(line, &res.ss) {
            for (style, text) in ranges {
                let len = text.len();
                if len > 0 {
                    line_spans.push((offset..(offset + len), style_to_rgb(style)));
                    offset += len;
                }
            }
        } else if !line.is_empty() {
            let fallback = if dark { 0xE7EAF0 } else { 0x1D2025 };
            line_spans.push((0..line.len(), fallback));
        }
        out.push(line_spans);
    }

    if let Ok(mut guard) = hl_cache().lock() {
        if guard.len() > 128 {
            guard.clear();
        }
        guard.insert(key, out.clone());
    }
    out
}

#[derive(Clone, Debug)]
pub struct Token {
    pub range: Range<usize>,
    pub rgb: u32,
    pub bold: bool,
    pub italic: bool,
}

fn highlight_tokens(language: &str, code: &str, dark: bool) -> Vec<Token> {
    const MAX_BODY: usize = 200_000;
    if code.len() > MAX_BODY {
        return vec![];
    }
    let res = resources();
    let Some(syntax) = res.ss.find_syntax_by_token(language) else {
        return vec![];
    };
    let theme = if dark { &res.dark } else { &res.light };
    let mut tokens = Vec::new();
    let mut lines = HighlightLines::new(syntax, theme);
    let mut offset = 0usize;
    for line in syntect::util::LinesWithEndings::from(code) {
        let Ok(spans) = lines.highlight_line(line, &res.ss) else {
            return vec![];
        };
        for (style, text) in spans {
            let fg = style.foreground;
            tokens.push(Token {
                range: offset..offset + text.len(),
                rgb: ((fg.r as u32) << 16) | ((fg.g as u32) << 8) | (fg.b as u32),
                bold: style.font_style.contains(FontStyle::BOLD),
                italic: style.font_style.contains(FontStyle::ITALIC),
            });
            offset += text.len();
        }
    }
    tokens
}

fn fnv1a_hash(text: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
    }
    hash
}

const MAX_HIGHLIGHT_ENTRIES: usize = 256;

struct TokenEntry {
    lang: u64,
    content: u64,
    dark: bool,
    tokens: Arc<[Token]>,
}

/// Per-block token cache keyed by language, content hash and appearance.
#[derive(Default)]
pub struct Highlights {
    entries: RefCell<HashMap<usize, TokenEntry>>,
}

impl Highlights {
    pub fn tokens(
        &self,
        index: usize,
        language: &str,
        body: &str,
        dark: bool,
    ) -> Option<Arc<[Token]>> {
        let lang = fnv1a_hash(language);
        let content = fnv1a_hash(body);
        if let Some(tokens) = self
            .entries
            .borrow()
            .get(&index)
            .filter(|e| e.lang == lang && e.content == content && e.dark == dark)
            .map(|e| Arc::clone(&e.tokens))
        {
            return Some(tokens);
        }
        let tokens: Arc<[Token]> = highlight_tokens(language, body, dark).into();
        let mut map = self.entries.borrow_mut();
        if !map.contains_key(&index) && map.len() >= MAX_HIGHLIGHT_ENTRIES {
            map.clear();
        }
        map.insert(
            index,
            TokenEntry {
                lang,
                content,
                dark,
                tokens: Arc::clone(&tokens),
            },
        );
        Some(tokens)
    }
}

pub fn highlight_html(lang: &str, code: &str, dark: bool) -> String {
    let res = resources();
    let syntax = find_syntax(&res.ss, lang);
    let theme = if dark { &res.dark } else { &res.light };
    highlighted_html_for_string(code, &res.ss, syntax, theme).unwrap_or_else(|_| {
        format!(
            "<pre><code>{}</code></pre>",
            crate::export::html::escape_html(code)
        )
    })
}

fn style_to_rgb(style: Style) -> u32 {
    let c = style.foreground;
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32)
}
