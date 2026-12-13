//! Lossless YAML frontmatter extraction and updates for Typst metadata sync.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMetadata {
    pub title: String,
    pub subtitle: String,
    pub author: String,
    pub date: String,
    pub show_cover: bool,
    pub show_toc: bool,
    pub toc_depth: u8,
    pub shift_headings: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontmatterData {
    pub has_frontmatter: bool,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    pub show_cover: Option<bool>,
    pub show_toc: Option<bool>,
    pub toc_depth: Option<u8>,
    pub shift_headings: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DelimiterKind {
    Yaml,
    Toml,
}

pub fn split_frontmatter(markdown: &str) -> Option<(&str, &str)> {
    split_frontmatter_with_kind(markdown).map(|(_, block, body)| (block, body))
}

fn split_frontmatter_with_kind(markdown: &str) -> Option<(DelimiterKind, &str, &str)> {
    let clean = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let (kind, fence, after_open) = if let Some(rest) = clean
        .strip_prefix("---\r\n")
        .or_else(|| clean.strip_prefix("---\n"))
    {
        (DelimiterKind::Yaml, "---", rest)
    } else {
        let rest = clean
            .strip_prefix("+++\r\n")
            .or_else(|| clean.strip_prefix("+++\n"))?;
        (DelimiterKind::Toml, "+++", rest)
    };

    let mut offset = 0usize;
    for segment in after_open.split_inclusive('\n') {
        let trimmed = segment.trim_end_matches(['\r', '\n']);
        if trimmed == fence {
            let block = &after_open[..offset];
            let body = &after_open[offset + segment.len()..];
            return Some((kind, block, body));
        }
        offset += segment.len();
    }
    if after_open[offset..].trim_end_matches(['\r', '\n']) == fence {
        return Some((kind, &after_open[..offset], ""));
    }
    None
}

fn unquote_yaml(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
            .replace("\\n", " ");
    }
    if let Some(inner) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        return inner.replace("''", "'");
    }
    trimmed.to_owned()
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub fn parse_frontmatter(markdown: &str) -> FrontmatterData {
    let Some((kind, block, _)) = split_frontmatter_with_kind(markdown) else {
        return FrontmatterData::default();
    };
    let mut data = FrontmatterData {
        has_frontmatter: true,
        ..Default::default()
    };
    for line in block.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let pair = match kind {
            DelimiterKind::Yaml => trimmed.split_once(':').or_else(|| trimmed.split_once('=')),
            DelimiterKind::Toml => trimmed.split_once('=').or_else(|| trimmed.split_once(':')),
        };
        let Some((key, val)) = pair else {
            continue;
        };
        let key_norm = key.trim().to_ascii_lowercase();
        let val_str = unquote_yaml(val);
        if val_str.is_empty() {
            continue;
        }
        match key_norm.as_str() {
            "title" => data.title = Some(val_str),
            "subtitle" => data.subtitle = Some(val_str),
            "author" => data.author = Some(val_str),
            "date" => data.date = Some(val_str),
            "showcover" | "show_cover" | "cover" => data.show_cover = parse_bool(&val_str),
            "showtoc" | "show_toc" | "toc" => data.show_toc = parse_bool(&val_str),
            "tocdepth" | "toc_depth" => {
                if let Ok(d) = val_str.parse::<u8>() {
                    data.toc_depth = Some(d.clamp(1, 5));
                }
            }
            "shiftheadings" | "shift_headings" => data.shift_headings = parse_bool(&val_str),
            _ => {}
        }
    }
    data
}

pub fn strip_frontmatter(markdown: &str) -> &str {
    match split_frontmatter(markdown) {
        Some((_, body)) => body,
        None => markdown.strip_prefix('\u{feff}').unwrap_or(markdown),
    }
}

pub fn infer_first_heading(markdown: &str) -> Option<String> {
    let body = strip_frontmatter(markdown);
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let t = rest.trim();
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yaml_frontmatter_metadata_cleanly() {
        let md = "---\ntitle: \"架构白皮书\"\nauthor: Will\nshowCover: false\ntocDepth: 3\n---\n\n# 引言\n";
        let fm = parse_frontmatter(md);
        assert!(fm.has_frontmatter);
        assert_eq!(fm.title.as_deref(), Some("架构白皮书"));
        assert_eq!(fm.author.as_deref(), Some("Will"));
        assert_eq!(fm.show_cover, Some(false));
        assert_eq!(fm.toc_depth, Some(3));
        assert_eq!(infer_first_heading(md).as_deref(), Some("引言"));
    }

    #[test]
    fn parses_plus_delimited_frontmatter() {
        let md =
            "+++\ntitle = \"TOML: Part 1\"\nauthor = \"Will\"\nshow_cover = false\n+++\n\n正文\n";
        let fm = parse_frontmatter(md);
        assert!(fm.has_frontmatter);
        assert_eq!(fm.title.as_deref(), Some("TOML: Part 1"));
        assert_eq!(fm.author.as_deref(), Some("Will"));
        assert_eq!(fm.show_cover, Some(false));
        assert_eq!(strip_frontmatter(md).trim(), "正文");
    }
}
