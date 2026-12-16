//! Lossless YAML frontmatter extraction and updates for Typst metadata sync.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PageMargin {
    Uniform(String),
    Sides {
        #[serde(default)]
        top: String,
        #[serde(default)]
        bottom: String,
        #[serde(default)]
        left: String,
        #[serde(default)]
        right: String,
        #[serde(default)]
        x: String,
        #[serde(default)]
        y: String,
    },
}

impl PageMargin {
    pub fn parse_shorthand(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let candidate = Self::Uniform(trimmed.to_owned());
        candidate.to_typst_expr().map(|_| candidate)
    }

    /// Validate and format into a safe Typst margin expression (`2.5cm` or `(top: ..., ...)`).
    pub fn to_typst_expr(&self) -> Option<String> {
        match self {
            Self::Uniform(raw) => {
                let parts: Vec<String> = raw
                    .split_whitespace()
                    .map(sanitize_typst_length)
                    .collect::<Option<Vec<_>>>()?;
                match parts.as_slice() {
                    [all] => Some(all.clone()),
                    [y, x] => Some(format!("(x: {x}, y: {y})")),
                    [top, x, bottom] => Some(format!("(top: {top}, bottom: {bottom}, x: {x})")),
                    [top, right, bottom, left] => Some(format!(
                        "(top: {top}, right: {right}, bottom: {bottom}, left: {left})"
                    )),
                    _ => None,
                }
            }
            Self::Sides {
                top,
                bottom,
                left,
                right,
                x,
                y,
            } => {
                let x_clean = sanitize_typst_length(x);
                let y_clean = sanitize_typst_length(y);
                let t = sanitize_typst_length(top).or_else(|| y_clean.clone());
                let b = sanitize_typst_length(bottom).or(y_clean);
                let l = sanitize_typst_length(left).or_else(|| x_clean.clone());
                let r = sanitize_typst_length(right).or(x_clean);
                let mut fields = Vec::with_capacity(4);
                if let Some(v) = t {
                    fields.push(format!("top: {v}"));
                }
                if let Some(v) = b {
                    fields.push(format!("bottom: {v}"));
                }
                if let Some(v) = l {
                    fields.push(format!("left: {v}"));
                }
                if let Some(v) = r {
                    fields.push(format!("right: {v}"));
                }
                (!fields.is_empty()).then(|| format!("({})", fields.join(", ")))
            }
        }
    }
}

pub fn sanitize_typst_length(raw: &str) -> Option<String> {
    let s = raw.trim();
    let (num_part, unit) = ["cm", "mm", "in", "pt", "em"]
        .into_iter()
        .find_map(|u| s.strip_suffix(u).map(|n| (n.trim(), u)))?;
    if num_part.is_empty()
        || num_part.starts_with('-')
        || !num_part
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '+')
    {
        return None;
    }
    let val: f64 = num_part.parse().ok()?;
    if !val.is_finite() || !(0.0..=2000.0).contains(&val) {
        return None;
    }
    let clean_num = num_part.strip_prefix('+').unwrap_or(num_part);
    Some(format!("{clean_num}{unit}"))
}

pub fn sanitize_typst_paper(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.len() > 32 {
        return None;
    }
    let mapped = match lower.as_str() {
        "letter" => "us-letter",
        "legal" => "us-legal",
        other => other,
    };
    let mut chars = mapped.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    if !mapped
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || mapped.ends_with('-')
        || mapped.contains("--")
    {
        return None;
    }
    Some(mapped.to_owned())
}

pub fn sanitize_doc_lang(raw: &str) -> Option<String> {
    let primary = raw
        .trim()
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if (2..=3).contains(&primary.len()) && primary.chars().all(|c| c.is_ascii_lowercase()) {
        Some(primary)
    } else {
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentMetadata {
    pub title: String,
    pub subtitle: String,
    pub author: String,
    pub date: String,
    pub version: String,
    pub organization: String,
    pub status: String,
    pub show_cover: bool,
    pub show_toc: bool,
    pub toc_depth: u8,
    pub shift_headings: bool,
    pub lang: String,
    pub paper: String,
    pub margin: Option<PageMargin>,
    pub chapter_break: Option<bool>,
    pub print_friendly: Option<bool>,
    pub title_mode: String,
    pub compact: Option<bool>,
    pub layout: PdfLayout,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PdfLayout {
    pub number_figures: Option<bool>,
    pub duplex: bool,
    pub spacious: bool,
    pub header: String,
    pub page_numbers: Option<bool>,
    pub document_id: String,
    pub revisions: Vec<[String; 4]>,
    pub wrap_code: Option<bool>,
    pub code_language: Option<bool>,
    pub line_numbers: bool,
    pub monochrome: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontmatterData {
    pub has_frontmatter: bool,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    pub version: Option<String>,
    pub organization: Option<String>,
    pub status: Option<String>,
    pub show_cover: Option<bool>,
    pub show_toc: Option<bool>,
    pub toc_depth: Option<u8>,
    pub shift_headings: Option<bool>,
    pub lang: Option<String>,
    pub paper: Option<String>,
    pub margin: Option<PageMargin>,
    pub chapter_break: Option<bool>,
    pub print_friendly: Option<bool>,
    pub title_mode: String,
    pub compact: Option<bool>,
    pub layout: PdfLayout,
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

// Preserve any additional pipe characters in the description column.
fn revision_fields(item: &str) -> Option<[String; 4]> {
    let row = unquote_yaml(item);
    let mut parts = row.splitn(4, '|').map(|s| s.trim().to_owned());
    let fields = [parts.next()?, parts.next()?, parts.next()?, parts.next()?];
    fields.iter().any(|s| !s.is_empty()).then_some(fields)
}

pub fn parse_frontmatter(markdown: &str) -> FrontmatterData {
    let Some((kind, block, _)) = split_frontmatter_with_kind(markdown) else {
        return FrontmatterData::default();
    };
    let mut data = FrontmatterData {
        has_frontmatter: true,
        ..Default::default()
    };
    let mut in_revisions = false;
    for line in block.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if in_revisions && let Some(item) = trimmed.strip_prefix("- ") {
            if let Some(row) = revision_fields(item) {
                data.layout.revisions.push(row);
            }
            continue;
        }
        in_revisions = false;
        let pair = match kind {
            DelimiterKind::Yaml => trimmed.split_once(':').or_else(|| trimmed.split_once('=')),
            DelimiterKind::Toml => trimmed.split_once('=').or_else(|| trimmed.split_once(':')),
        };
        let Some((key, val)) = pair else {
            continue;
        };
        let key_norm = key.trim().to_ascii_lowercase();
        if kind == DelimiterKind::Yaml && key_norm == "revisions" && val.trim().is_empty() {
            in_revisions = true;
            continue;
        }
        let val_str = unquote_yaml(val);
        if val_str.is_empty() {
            continue;
        }
        match key_norm.as_str() {
            "title" => data.title = Some(val_str),
            "subtitle" => data.subtitle = Some(val_str),
            "author" => data.author = Some(val_str),
            "date" => data.date = Some(val_str),
            "version" | "ver" | "rev" => data.version = Some(val_str),
            "org" | "organization" | "organisation" | "department" | "dept" | "company"
            | "unit" => {
                data.organization = Some(val_str);
            }
            "status" | "classification" | "state" => data.status = Some(val_str),
            "showcover" | "show_cover" | "cover" => data.show_cover = parse_bool(&val_str),
            "showtoc" | "show_toc" | "toc" => data.show_toc = parse_bool(&val_str),
            "tocdepth" | "toc_depth" => {
                if let Ok(d) = val_str.parse::<u8>() {
                    data.toc_depth = Some(d.clamp(1, 5));
                }
            }
            "shiftheadings" | "shift_headings" => data.shift_headings = parse_bool(&val_str),
            "lang" | "language" => data.lang = sanitize_doc_lang(&val_str),
            "paper" | "pagesize" | "page_size" => data.paper = sanitize_typst_paper(&val_str),
            "margin" | "pagemargin" | "page_margin" => {
                data.margin = PageMargin::parse_shorthand(&val_str);
            }
            "chapterbreak" | "chapter_break" => data.chapter_break = parse_bool(&val_str),
            "titlemode" | "title_mode" => data.title_mode = val_str.to_ascii_lowercase(),
            "compact" => data.compact = parse_bool(&val_str),
            "numberfigures" | "number_figures" => data.layout.number_figures = parse_bool(&val_str),
            "duplex" => data.layout.duplex = parse_bool(&val_str).unwrap_or(false),
            "density" => {
                data.layout.spacious = val_str.eq_ignore_ascii_case("spacious");
                data.compact = Some(val_str.eq_ignore_ascii_case("compact"));
            }
            "header" => data.layout.header = val_str.to_ascii_lowercase(),
            "pagenumbers" | "page_numbers" => data.layout.page_numbers = parse_bool(&val_str),
            "documentid" | "document_id" => data.layout.document_id = val_str,
            "wrapcode" | "wrap_code" => data.layout.wrap_code = parse_bool(&val_str),
            "codelanguage" | "code_language" => data.layout.code_language = parse_bool(&val_str),
            "linenumbers" | "line_numbers" => {
                data.layout.line_numbers = parse_bool(&val_str).unwrap_or(false)
            }
            "monochrome" => data.layout.monochrome = parse_bool(&val_str).unwrap_or(false),
            "printfriendly" | "print_friendly" | "lightprint" | "light_print" => {
                data.print_friendly = parse_bool(&val_str);
            }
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
    use super::compiler::{append_heading_text, markdown_options};
    use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

    // Only a top-level H1 can name a document. Markdown inside a fence, a
    // quotation, a list or a footnote must not leak into the cover.
    let mut events = Parser::new_ext(strip_frontmatter(markdown), markdown_options());
    let mut depth = 0usize;
    while let Some(event) = events.next() {
        match event {
            Event::Start(Tag::Heading {
                level: HeadingLevel::H1,
                ..
            }) if depth == 0 => {
                let mut heading = String::new();
                let mut image_start = None;
                for inline in events.by_ref() {
                    if matches!(inline, Event::End(TagEnd::Heading(_))) {
                        break;
                    }
                    append_heading_text(&mut heading, &mut image_start, &inline);
                }
                let text = heading.trim();
                if !text.is_empty() {
                    return Some(text.to_owned());
                }
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_list_keeps_order_and_stops_at_the_next_field() {
        let md = r#"---
documentId: API-203
revisions:
  - "v1 | 2026-12-15 | 张三 | 新建"
  # Unrelated colons in the notes are not metadata.
  - 'v2 | 2026-12-16 | O''Connor | Fix: A | B'
  - incomplete
  - " | | | "
status: Draft
tags:
  - "1 | 2 | 3 | 4"
---
"#;
        let fm = parse_frontmatter(md);
        assert_eq!(fm.layout.document_id, "API-203");
        assert_eq!(fm.status.as_deref(), Some("Draft"));
        assert_eq!(fm.layout.revisions.len(), 2);
        assert_eq!(fm.layout.revisions[0], ["v1", "2026-12-15", "张三", "新建"]);
        assert_eq!(
            fm.layout.revisions[1],
            ["v2", "2026-12-16", "O'Connor", "Fix: A | B"]
        );
    }

    #[test]
    fn parses_yaml_frontmatter_metadata_cleanly() {
        let md = "---\ntitle: \"架构白皮书\"\nauthor: Will\nversion: v2.1\norg: MarkType Lab\nstatus: 内部公开\nshowCover: false\ntocDepth: 3\npaper: Letter\nmargin: 2cm 2.4cm\nlang: zh-CN\nprintFriendly: true\nchapterBreak: false\n---\n\n# 引言\n";
        let fm = parse_frontmatter(md);
        assert!(fm.has_frontmatter);
        assert_eq!(fm.title.as_deref(), Some("架构白皮书"));
        assert_eq!(fm.author.as_deref(), Some("Will"));
        assert_eq!(fm.version.as_deref(), Some("v2.1"));
        assert_eq!(fm.organization.as_deref(), Some("MarkType Lab"));
        assert_eq!(fm.status.as_deref(), Some("内部公开"));
        assert_eq!(fm.show_cover, Some(false));
        assert_eq!(fm.toc_depth, Some(3));
        assert_eq!(fm.paper.as_deref(), Some("us-letter"));
        assert_eq!(
            fm.margin
                .as_ref()
                .and_then(PageMargin::to_typst_expr)
                .as_deref(),
            Some("(x: 2.4cm, y: 2cm)")
        );
        assert_eq!(fm.lang.as_deref(), Some("zh"));
        assert_eq!(fm.print_friendly, Some(true));
        assert_eq!(fm.chapter_break, Some(false));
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

    #[test]
    fn rejects_unsafe_paper_and_margin_injections() {
        assert_eq!(sanitize_typst_paper("a4); #panic()"), None);
        assert_eq!(sanitize_typst_length("-2cm"), None);
        assert_eq!(sanitize_typst_length("2cm + 1pt"), None);
        assert_eq!(PageMargin::parse_shorthand("2cm; #panic()"), None);
    }
}
