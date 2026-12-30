//! Offline standalone HTML5 exporter with MathML, callouts, TOC, and optional asset inlining.

use super::raw_html::{Disclosures, InlineTags, Target, coalesce_html};
use super::{ExportImage, ExportPalette, Footnotes, HighlightHook, MermaidHook, hex_color};
use crate::mv_core::markdown::github_heading_slug;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd,
};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub struct HtmlExportOptions<'a> {
    pub title: &'a str,
    pub palette: ExportPalette,
    pub light_print: bool,
    pub english: bool,
    pub base_dir: Option<&'a Path>,
    pub inline_local_images: bool,
    pub show_toc: bool,
    pub highlight_code: Option<HighlightHook<'a>>,
    pub render_mermaid: Option<MermaidHook<'a>>,
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_escaped(&mut out, s);
    out
}

fn push_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

/// Convert common LaTeX expressions into clean native MathML markup.
pub fn latex_to_mathml(latex: &str, display: bool) -> String {
    let trimmed = latex.trim();
    let inner = convert_latex_tokens(trimmed, 0);
    if display {
        format!(
            "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\">{inner}</math>"
        )
    } else {
        format!(
            "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">{inner}</math>"
        )
    }
}

pub(super) fn sanitize_href(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "#".to_owned();
    }
    if let Some(fragment) = trimmed.strip_prefix('#') {
        let slug = github_heading_slug(&super::percent_decode_path(fragment));
        return format!("#{slug}");
    }
    if allowed_reference(trimmed, false) {
        trimmed.to_owned()
    } else {
        "#".to_owned()
    }
}

/// Inspect only the scheme. A colon in a file's query or fragment does
/// not introduce a scheme. Never copy a Windows drive or UNC path to HTML.
fn allowed_reference(url: &str, image: bool) -> bool {
    let clean = url
        .chars()
        .filter(|c| !c.is_control() && !c.is_ascii_whitespace());
    let start: String = clean.clone().take(4).collect();
    if start.starts_with('\\')
        || start.starts_with("/\\")
        || matches!(start.as_bytes(), [b'/', drive, b':', ..] if drive.is_ascii_alphabetic())
    {
        return false;
    }
    let prefix: String = clean
        .take_while(|&c| !matches!(c, '/' | '?' | '#'))
        .collect();
    let Some((scheme, _)) = prefix.split_once(':') else {
        return true;
    };
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => true,
        "mailto" => !image,
        "data" => {
            image
                && url
                    .get(..11)
                    .is_some_and(|s| s.eq_ignore_ascii_case("data:image/"))
        }
        _ => false,
    }
}

pub(super) fn link_tag(href: &str, title: &str) -> String {
    let href = escape_html(href);
    if title.is_empty() {
        format!("<a href=\"{href}\">")
    } else {
        format!("<a href=\"{href}\" title=\"{}\">", escape_html(title))
    }
}

fn read_sup_or_sub(chars: &[char], mut i: usize) -> Option<(bool, String, usize)> {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i < chars.len() && (chars[i] == '^' || chars[i] == '_') {
        let is_sup = chars[i] == '^';
        let (arg, ni) = read_braced(chars, i + 1);
        Some((is_sup, arg, ni))
    } else {
        None
    }
}

fn convert_latex_tokens(input: &str, depth: usize) -> String {
    // Preserve unusually deep input as readable text instead of recursing
    // indefinitely on a malformed formula.
    if depth >= 48 {
        return format!("<mtext>{}</mtext>", escape_html(input));
    }
    let nested = |s: &str| convert_latex_tokens(s, depth + 1);
    let mut atoms: Vec<String> = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '\\' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let cmd: String = chars[start..i].iter().collect();
            let node = match cmd.as_str() {
                "frac" | "dfrac" | "tfrac" => {
                    let (num, ni) = read_braced(&chars, i);
                    let (den, di) = read_braced(&chars, ni);
                    i = di;
                    format!(
                        "<mfrac><mrow>{}</mrow><mrow>{}</mrow></mfrac>",
                        nested(&num),
                        nested(&den)
                    )
                }
                "sqrt" => {
                    let degree = super::root_degree(&chars, &mut i);
                    let (body, ni) = read_braced(&chars, i);
                    i = ni;
                    let body = nested(&body);
                    if let Some(index) = degree {
                        let index = nested(&index.iter().collect::<String>());
                        format!("<mroot><mrow>{body}</mrow><mrow>{index}</mrow></mroot>")
                    } else {
                        format!("<msqrt><mrow>{body}</mrow></msqrt>")
                    }
                }
                "bar" | "overline" | "vec" | "hat" | "dot" | "ddot" => {
                    let accent = match cmd.as_str() {
                        "vec" => "→",
                        "hat" => "^",
                        "dot" => "˙",
                        "ddot" => "¨",
                        _ => "¯",
                    };
                    let (arg, end) = read_braced(&chars, i);
                    i = end;
                    format!(
                        "<mover accent=\"true\"><mrow>{}</mrow><mo>{accent}</mo></mover>",
                        nested(&arg)
                    )
                }
                "text" | "textrm" | "mbox" | "mathrm" | "operatorname" => {
                    let (arg, end) = read_braced(&chars, i);
                    i = end;
                    let text = escape_html(&arg);
                    if matches!(cmd.as_str(), "mathrm" | "operatorname") {
                        format!("<mi mathvariant=\"normal\">{text}</mi>")
                    } else {
                        format!("<mtext>{text}</mtext>")
                    }
                }
                "left" | "right" => String::new(),
                "sum" => "<mo>&sum;</mo>".to_owned(),
                "prod" => "<mo>&prod;</mo>".to_owned(),
                "int" => "<mo>&int;</mo>".to_owned(),
                "cup" => "<mo>∪</mo>".to_owned(),
                "cap" => "<mo>∩</mo>".to_owned(),
                "infty" => "<mi>&infin;</mi>".to_owned(),
                "alpha" | "beta" | "gamma" | "delta" | "epsilon" | "zeta" | "eta" | "theta"
                | "iota" | "kappa" | "lambda" | "mu" | "nu" | "xi" | "omicron" | "pi" | "rho"
                | "sigma" | "tau" | "upsilon" | "phi" | "chi" | "psi" | "omega" | "Gamma"
                | "Delta" | "Theta" | "Lambda" | "Xi" | "Pi" | "Sigma" | "Upsilon" | "Phi"
                | "Psi" | "Omega" => format!("<mi>&{cmd};</mi>"),
                "pm" => "<mo>±</mo>".to_owned(),
                "mp" => "<mo>∓</mo>".to_owned(),
                "div" => "<mo>÷</mo>".to_owned(),
                "partial" => "<mo>∂</mo>".to_owned(),
                "nabla" => "<mo>∇</mo>".to_owned(),
                "in" => "<mo>∈</mo>".to_owned(),
                "notin" => "<mo>∉</mo>".to_owned(),
                "forall" => "<mo>∀</mo>".to_owned(),
                "exists" => "<mo>∃</mo>".to_owned(),
                "subset" => "<mo>⊂</mo>".to_owned(),
                "subseteq" => "<mo>⊆</mo>".to_owned(),
                "times" => "<mo>&times;</mo>".to_owned(),
                "cdot" => "<mo>&middot;</mo>".to_owned(),
                "leq" => "<mo>&le;</mo>".to_owned(),
                "geq" => "<mo>&ge;</mo>".to_owned(),
                "neq" => "<mo>&ne;</mo>".to_owned(),
                "approx" => "<mo>&approx;</mo>".to_owned(),
                "to" | "rightarrow" => "<mo>&rarr;</mo>".to_owned(),
                "leftarrow" => "<mo>&larr;</mo>".to_owned(),
                "" => {
                    if i < chars.len() {
                        let s = format!("<mo>{}</mo>", escape_html(&chars[i].to_string()));
                        i += 1;
                        s
                    } else {
                        String::new()
                    }
                }
                other => format!("<mi>{}</mi>", escape_html(other)),
            };
            if !node.is_empty() {
                atoms.push(node);
            }
            continue;
        }

        if ch == '^' || ch == '_' {
            let is_sup = ch == '^';
            i += 1;
            let (arg, ni) = read_braced(&chars, i);
            i = ni;
            let base = atoms.pop().unwrap_or_else(|| "<mrow></mrow>".to_owned());
            if let Some((next_is_sup, next_arg, next_i)) = read_sup_or_sub(&chars, i)
                && next_is_sup != is_sup
            {
                i = next_i;
                let (sub, sup) = if is_sup {
                    (next_arg, arg)
                } else {
                    (arg, next_arg)
                };
                atoms.push(format!(
                    "<msubsup>{base}<mrow>{}</mrow><mrow>{}</mrow></msubsup>",
                    nested(&sub),
                    nested(&sup)
                ));
            } else {
                let tag = if is_sup { "msup" } else { "msub" };
                atoms.push(format!(
                    "<{tag}>{base}<mrow>{}</mrow></{tag}>",
                    nested(&arg)
                ));
            }
            continue;
        }

        if ch == '{' {
            let (grp, ni) = read_braced(&chars, i);
            i = ni;
            atoms.push(format!("<mrow>{}</mrow>", nested(&grp)));
            continue;
        }

        if ch.is_ascii_digit() || ch == '.' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num: String = chars[start..i].iter().collect();
            atoms.push(format!("<mn>{}</mn>", escape_html(&num)));
        } else if ch.is_alphabetic() {
            atoms.push(format!("<mi>{}</mi>", escape_html(&ch.to_string())));
            i += 1;
        } else {
            atoms.push(format!("<mo>{}</mo>", escape_html(&ch.to_string())));
            i += 1;
        }
    }
    atoms.concat()
}

fn read_braced(chars: &[char], mut i: usize) -> (String, usize) {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return (String::new(), i);
    }
    if chars[i] == '\\' {
        let start = i;
        i += 1;
        while i < chars.len() && chars[i].is_ascii_alphabetic() {
            i += 1;
        }
        if i == start + 1 && i < chars.len() {
            i += 1;
        }
        return (chars[start..i].iter().collect(), i);
    }
    if chars[i] != '{' {
        return (chars[i].to_string(), i + 1);
    }
    i += 1;
    let start = i;
    let mut depth = 1usize;
    while i < chars.len() && depth > 0 {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if chars[i] == '{' {
            depth += 1;
        } else if chars[i] == '}' {
            depth -= 1;
            if depth == 0 {
                let s: String = chars[start..i].iter().collect();
                return (s, i + 1);
            }
        }
        i += 1;
    }
    (chars[start..i].iter().collect(), i)
}

fn append_base64(out: &mut String, bytes: &[u8]) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    out.reserve(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3F] as char);
        out.push(TABLE[(triple >> 12) & 0x3F] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(triple >> 6) & 0x3F] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[triple & 0x3F] as char);
        } else {
            out.push('=');
        }
    }
}

fn app_favicon_data_uri() -> &'static str {
    static URI: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    URI.get_or_init(|| {
        let mut uri = String::from("data:image/svg+xml;base64,");
        append_base64(&mut uri, include_bytes!("../../assets/icons/marktype.svg"));
        uri
    })
}

/// Convert path components separately. A file named "a#b%20.png" must not
/// become a fragment or point to a different file after URL decoding.
fn relative_url(from_dir: &Path, target: &Path) -> Option<String> {
    use std::fmt::Write;
    let common = from_dir
        .components()
        .zip(target.components())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 || !target.is_absolute() || !from_dir.is_absolute() {
        return None;
    }
    let mut url = "../".repeat(from_dir.components().count() - common);
    for part in target.components().skip(common) {
        let std::path::Component::Normal(part) = part else {
            return None;
        };
        if !url.is_empty() && !url.ends_with('/') {
            url.push('/');
        }
        for b in part.to_str()?.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                url.push(b as char);
            } else {
                write!(url, "%{b:02X}").ok()?;
            }
        }
    }
    Some(url)
}

pub(super) struct RelativeLinks {
    prefix: Option<String>,
    unresolved: std::cell::Cell<bool>,
}

impl RelativeLinks {
    pub(super) fn rebase(&self, href: String) -> String {
        match &self.prefix {
            Some(prefix) if !prefix.is_empty() => {
                format!("{}/{href}", prefix.trim_end_matches('/'))
            }
            Some(_) => href,
            None => {
                // In particular, there is no relative path between Windows volumes.
                // Don't expose the absolute path of a document on the author's machine.
                self.unresolved.set(true);
                href
            }
        }
    }
}

struct ImageResolver<'a> {
    base_dir: Option<&'a Path>,
    output_dir: Option<PathBuf>,
    links: &'a RelativeLinks,
    inline: bool,
    remaining_bytes: usize,
    preview_fallback: bool,
    english: bool,
    warnings: Vec<String>,
}

impl ImageResolver<'_> {
    fn warn(&mut self, src: &str, en: &str, zh: &str) {
        // Signed URLs can contain credentials. Reports, notices and logs need
        // the server name or a local filename, never the entire query string.
        let path = src.split(['?', '#']).next().unwrap_or_default();
        let label = match path.split_once("//") {
            Some((_, authority)) => authority
                .split('/')
                .next()
                .unwrap_or_default()
                .rsplit('@')
                .next()
                .unwrap_or_default(),
            None => path,
        };
        let label: String = label
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect();
        self.warnings.push(if self.english {
            format!("Image not embedded ({en}): {label}")
        } else {
            format!("图片未嵌入（{zh}）：{label}")
        });
    }

    fn resolve(&mut self, raw_url: &str) -> Option<String> {
        let safe_url = raw_url.trim();
        if safe_url.is_empty() || !allowed_reference(safe_url, true) {
            self.warn(raw_url, "invalid source", "来源无效");
            return None;
        }
        let lower = safe_url
            .chars()
            .take(11)
            .collect::<String>()
            .to_ascii_lowercase();
        if lower.starts_with("data:image/") {
            return Some(safe_url.to_owned());
        }
        if lower.starts_with("https:") || lower.starts_with("http:") || lower.starts_with("//") {
            if self.inline {
                self.warn(safe_url, "requires a network connection", "需要联网加载");
            }
            return Some(safe_url.to_owned());
        }
        if !self.inline && self.output_dir.is_none() && self.links.prefix.is_some() {
            // Copying HTML has no destination. Leave links relative to the note.
            return Some(safe_url.to_owned());
        }
        let Some(candidate) = super::resolve_confined_local_image(safe_url, self.base_dir) else {
            self.warn(
                safe_url,
                "missing or outside the document folder",
                "文件不存在或超出文档目录",
            );
            if safe_url.starts_with('/') {
                return Some(safe_url.to_owned());
            }
            // A missing relative file may exist in the receiving folder.
            // In linked mode point back to the original location so that
            // restoring the image there also repairs the exported page.
            if self.inline || self.links.prefix.is_none() {
                return None;
            }
            return Some(self.links.rebase(safe_url.to_owned()));
        };
        if self.inline || self.preview_fallback {
            match embed_image(&candidate, &mut self.remaining_bytes) {
                Ok(mut uri) => {
                    // An SVG fragment can select a particular view of the file.
                    if let Some((_, fragment)) = safe_url.split_once('#') {
                        uri.push('#');
                        uri.push_str(fragment);
                    }
                    return Some(uri);
                }
                Err((en, zh)) => {
                    self.warn(safe_url, en, zh);
                    self.links.prefix.as_ref()?;
                }
            }
        }
        if let Some(dir) = &self.output_dir
            && let Some(mut url) = relative_url(dir, &candidate)
        {
            if let Some(i) = safe_url.find(['?', '#']) {
                url.push_str(&safe_url[i..]);
            }
            return Some(url);
        }
        if self.links.prefix.is_none() || self.output_dir.is_some() {
            self.warn(
                safe_url,
                "save on the same drive or embed local images",
                "请保存到文稿所在磁盘或启用嵌入本地图片",
            );
        }
        None
    }
}

fn embed_image(path: &Path, remaining: &mut usize) -> Result<String, (&'static str, &'static str)> {
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => return Err(("unsupported image format", "不支持的图片格式")),
    };
    let read_error = ("read failed", "读取失败");
    let too_large = if *remaining < MAX_BYTES {
        ("total over 256 MiB", "嵌入图片合计超过 256 MiB")
    } else {
        ("over 8 MiB", "超过 8 MiB")
    };
    let limit = MAX_BYTES.min(*remaining);
    let file = fs::File::open(path).map_err(|_| read_error)?;
    if file.metadata().map_err(|_| read_error)?.len() > limit as u64 {
        return Err(too_large);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| read_error)?;
    if bytes.len() > limit {
        return Err(too_large);
    }
    *remaining -= bytes.len();
    let mut uri = format!("data:{mime};base64,");
    append_base64(&mut uri, &bytes);
    Ok(uri)
}

fn render_image(image: &ExportImage, resolver: &mut ImageResolver<'_>) -> String {
    let Some(url) = resolver.resolve(&image.src) else {
        let mut label = if resolver.english {
            "Image unavailable".to_owned()
        } else {
            "图片不可用".to_owned()
        };
        if !image.alt.trim().is_empty() {
            label.push_str(" · ");
            label.push_str(&escape_html(&image.alt));
        }
        return format!("<span class=\"missing-image\">{label}</span>");
    };
    let mut img = String::with_capacity(url.len() + image.alt.len() + 80);
    img.push_str("<img src=\"");
    push_escaped(&mut img, &url);
    img.push_str("\" alt=\"");
    push_escaped(&mut img, &image.alt);
    img.push('"');
    if let Some(title) = &image.title {
        img.push_str(&format!(" title=\"{}\"", escape_html(title)));
    }
    if let Some(width) = image.width {
        img.push_str(&format!(" width=\"{width}\""));
    }
    img.push_str(" loading=\"lazy\" />");
    match image.align.as_deref() {
        Some(align @ ("center" | "right")) => {
            format!("<span style=\"display:block;text-align:{align}\">{img}</span>")
        }
        _ => img,
    }
}

fn heading_id(plain: &str, used: &mut HashMap<String, usize>) -> String {
    let mut base = github_heading_slug(plain);
    if base.is_empty() {
        base = format!("sec-{}", used.len() + 1);
    }
    let mut id = base.clone();
    let mut suffix = used.get(&base).copied().unwrap_or(0);
    while used.contains_key(&id) {
        suffix += 1;
        id = format!("{base}-{suffix}");
    }
    used.insert(base, suffix);
    used.entry(id.clone()).or_default();
    id
}

pub fn export_to_html(source: &str, opts: HtmlExportOptions<'_>) -> String {
    export_html(source, opts, None).html
}

pub struct HtmlExportResult {
    pub html: String,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct HtmlFile<'a> {
    pub path: &'a Path,
    pub preview: bool,
}

/// Export for a known destination so that any images that cannot be embedded
/// can still be referenced relative to the HTML file, not the original note.
pub fn export_to_html_with_report(
    source: &str,
    opts: HtmlExportOptions<'_>,
    output_path: &Path,
) -> HtmlExportResult {
    export_html(
        source,
        opts,
        Some(HtmlFile {
            path: output_path,
            preview: false,
        }),
    )
}

pub(crate) fn export_html(
    source: &str,
    opts: HtmlExportOptions<'_>,
    output: Option<HtmlFile<'_>>,
) -> HtmlExportResult {
    let output_dir = output.and_then(|file| file.path.parent());
    let directory = output_dir.and_then(|dir| {
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        fs::canonicalize(dir).ok()
    });
    // Compute the URL from the exported file back to the note's folder once.
    // Keep the original href suffix intact, even for missing files or links
    // containing encoded path components, a query string, or a fragment.
    let prefix = match (output_dir, opts.base_dir) {
        (Some(_), Some(base)) => directory
            .as_deref()
            .zip(fs::canonicalize(base).ok())
            .and_then(|(out, base)| relative_url(out, &base)),
        _ => Some(String::new()),
    };
    let links = RelativeLinks {
        prefix,
        unresolved: std::cell::Cell::new(false),
    };
    let mut images = ImageResolver {
        base_dir: opts.base_dir,
        output_dir: directory,
        inline: opts.inline_local_images,
        remaining_bytes: super::MAX_TOTAL_IMAGE_BYTES,
        // A Windows preview often resides on a different drive. Use an
        // in-scope copy for display only. Never write an absolute file URL.
        preview_fallback: output.is_some_and(|file| file.preview) && links.prefix.is_none(),
        english: opts.english,
        warnings: Vec::new(),
        links: &links,
    };
    let target = Target::Html(&links);
    let palette = if opts.light_print {
        ExportPalette::default()
    } else {
        opts.palette
    };

    let md_opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_GFM;

    let mut body = String::new();
    let mut toc: Vec<(u8, String, String)> = Vec::new();
    let mut in_heading: Option<(u8, String, String)> = None;
    let mut in_code: Option<(String, String)> = None;
    let mut in_metadata = false;
    let mut in_table_head = false;
    let mut table_aligns: Vec<Alignment> = Vec::new();
    let mut table_col = 0usize;
    let mut in_image: Option<ExportImage> = None;
    let mut nested_images = 0;
    let mut heading_ids = HashMap::new();
    let mut footnotes = Footnotes::default();

    let mut tags = InlineTags::default();
    let mut disclosures = Disclosures::default();
    let mut html_block = 0;
    let mut mermaid = super::MermaidRenderer::new(source, opts.render_mermaid, opts.english);
    let parser = coalesce_html(Parser::new_ext(source, md_opts));
    for (event, start) in parser {
        if in_metadata {
            if matches!(event, Event::End(TagEnd::MetadataBlock(_))) {
                in_metadata = false;
            }
            continue;
        }
        if let Some((lang, mut code_buf)) = in_code.take() {
            match event {
                Event::Text(t) | Event::Code(t) => {
                    code_buf.push_str(&t);
                    in_code = Some((lang, code_buf));
                    continue;
                }
                Event::End(TagEnd::CodeBlock) => {
                    if lang.eq_ignore_ascii_case("mermaid") {
                        match mermaid.render(&code_buf, start, Ok) {
                            Ok(svg) => {
                                // Each renderer invocation reuses internal IDs for
                                // arrows and other markers. Keep diagrams in their
                                // own SVG documents to avoid clashes with headers
                                // and other diagrams on the same page.
                                let label = if opts.english {
                                    format!("Mermaid diagram {}", mermaid.index)
                                } else {
                                    format!("Mermaid 图表 {}", mermaid.index)
                                };
                                let alt = code_buf
                                    .lines()
                                    .find_map(|line| line.trim().strip_prefix("accTitle:"))
                                    .map(str::trim)
                                    .filter(|title| !title.is_empty())
                                    .unwrap_or(&label);
                                body.push_str("<div class=\"mermaid-card\"><img src=\"data:image/svg+xml;base64,");
                                append_base64(&mut body, svg.as_bytes());
                                body.push_str("\" alt=\"");
                                body.push_str(&escape_html(alt));
                                body.push_str("\" /></div>\n");
                                continue;
                            }
                            Err(warning) => images.warnings.push(warning),
                        }
                    }
                    body.push_str("<div class=\"code-card\">");
                    // A narrow phone fits roughly 32 monospace characters.
                    // Keep short, unlabelled snippets free of added controls.
                    let wrap = code_buf.lines().any(|line| line.len() >= 32);
                    if !lang.is_empty() || wrap {
                        body.push_str("<div class=\"code-tools\">");
                        if !lang.is_empty() {
                            body.push_str("<span class=\"code-lang\">");
                            body.push_str(&escape_html(&lang));
                            body.push_str("</span>");
                        }
                        if wrap {
                            let label = if opts.english {
                                "Wrap lines"
                            } else {
                                "自动换行"
                            };
                            body.push_str(&format!(
                                "<label class=\"code-wrap\"><input type=\"checkbox\" />{label}</label>"
                            ));
                        }
                        body.push_str("</div>");
                    }
                    if let Some(hl) = opts.highlight_code {
                        body.push_str(&hl(&lang, &code_buf));
                    } else {
                        body.push_str("<pre><code>");
                        body.push_str(&escape_html(&code_buf));
                        body.push_str("</code></pre>");
                    }
                    body.push_str("</div>\n");
                    continue;
                }
                _ => {
                    in_code = Some((lang, code_buf));
                    continue;
                }
            }
        }

        if let Some(image) = &mut in_image {
            match event {
                Event::Text(t) | Event::Code(t) | Event::InlineMath(t) | Event::DisplayMath(t) => {
                    image.alt.push_str(&t);
                }
                Event::SoftBreak | Event::HardBreak => image.alt.push(' '),
                Event::Start(Tag::Image { .. }) => nested_images += 1,
                Event::End(TagEnd::Image) if nested_images > 0 => nested_images -= 1,
                Event::End(TagEnd::Image) => {
                    image.finish_markdown_alt();
                    push_target(
                        &mut in_heading,
                        &mut body,
                        &render_image(image, &mut images),
                        &image.alt,
                    );
                    in_image = None;
                }
                _ => {}
            }
            continue;
        }

        disclosures.observe(&event);
        if let Event::End(end) = event
            && tags.end_of_run(end)
        {
            push_target(&mut in_heading, &mut body, &tags.finish(), "");
        }
        match event {
            Event::Start(Tag::MetadataBlock(_)) => in_metadata = true,
            Event::Start(Tag::Heading { level, .. }) => {
                let lvl = match level {
                    pulldown_cmark::HeadingLevel::H1 => 1,
                    pulldown_cmark::HeadingLevel::H2 => 2,
                    pulldown_cmark::HeadingLevel::H3 => 3,
                    pulldown_cmark::HeadingLevel::H4 => 4,
                    pulldown_cmark::HeadingLevel::H5 => 5,
                    pulldown_cmark::HeadingLevel::H6 => 6,
                };
                in_heading = Some((lvl, String::new(), String::new()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((lvl, html_inner, plain)) = in_heading.take() {
                    let id = heading_id(&plain, &mut heading_ids);
                    if opts.show_toc && !plain.trim().is_empty() {
                        toc.push((lvl, id.clone(), plain));
                    }
                    body.push_str(&format!("<h{lvl} id=\"{id}\">{html_inner}</h{lvl}>\n"));
                }
            }
            Event::Start(Tag::Paragraph) => body.push_str("<p>"),
            Event::End(TagEnd::Paragraph) => body.push_str("</p>\n"),
            Event::Start(Tag::BlockQuote(kind)) => {
                if let Some(k) = kind {
                    let (cls, en, zh) = match k {
                        BlockQuoteKind::Note => ("note", "Note", "说明"),
                        BlockQuoteKind::Tip => ("tip", "Tip", "提示"),
                        BlockQuoteKind::Important => ("important", "Important", "重要"),
                        BlockQuoteKind::Warning => ("warning", "Warning", "注意"),
                        BlockQuoteKind::Caution => ("caution", "Caution", "警示"),
                    };
                    body.push_str(&format!(
                        "<blockquote class=\"callout callout-{cls}\"><div class=\"callout-title\">{}</div>",
                        if opts.english { en } else { zh }
                    ));
                } else {
                    body.push_str("<blockquote>");
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => body.push_str("</blockquote>\n"),
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                in_code = Some((lang, String::new()));
            }
            Event::Start(Tag::List(Some(start))) => {
                if start == 1 {
                    body.push_str("<ol>\n");
                } else {
                    body.push_str(&format!("<ol start=\"{start}\">\n"));
                }
            }
            Event::Start(Tag::List(None)) => body.push_str("<ul>\n"),
            Event::End(TagEnd::List(true)) => body.push_str("</ol>\n"),
            Event::End(TagEnd::List(false)) => body.push_str("</ul>\n"),
            Event::Start(Tag::Item) => body.push_str("<li>"),
            Event::End(TagEnd::Item) => body.push_str("</li>\n"),
            Event::TaskListMarker(checked) => {
                let attr = if checked { " checked" } else { "" };
                body.push_str(&format!(
                    "<input type=\"checkbox\" disabled{attr} class=\"task-cb\" /> "
                ));
            }
            Event::Start(Tag::Table(aligns)) => {
                table_aligns = aligns;
                body.push_str("<div class=\"table-wrap\"><table>\n");
            }
            Event::End(TagEnd::Table) => {
                body.push_str("</tbody></table></div>\n");
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                table_col = 0;
                body.push_str("<thead><tr>");
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                body.push_str("</tr></thead>\n<tbody>\n");
            }
            Event::Start(Tag::TableRow) => {
                table_col = 0;
                body.push_str("<tr>");
            }
            Event::End(TagEnd::TableRow) => body.push_str("</tr>\n"),
            Event::Start(Tag::TableCell) => {
                let tag = if in_table_head { "th" } else { "td" };
                let align_attr = match table_aligns
                    .get(table_col)
                    .copied()
                    .unwrap_or(Alignment::None)
                {
                    Alignment::Left => " style=\"text-align:left\"",
                    Alignment::Center => " style=\"text-align:center\"",
                    Alignment::Right => " style=\"text-align:right\"",
                    Alignment::None => "",
                };
                table_col += 1;
                body.push_str(&format!("<{tag}{align_attr}>"));
            }
            Event::End(TagEnd::TableCell) => {
                let tag = if in_table_head { "th" } else { "td" };
                body.push_str(&format!("</{tag}>"));
            }
            Event::Start(Tag::Strong) => push_target(&mut in_heading, &mut body, "<strong>", ""),
            Event::End(TagEnd::Strong) => push_target(&mut in_heading, &mut body, "</strong>", ""),
            Event::Start(Tag::Emphasis) => push_target(&mut in_heading, &mut body, "<em>", ""),
            Event::End(TagEnd::Emphasis) => push_target(&mut in_heading, &mut body, "</em>", ""),
            Event::Start(Tag::Strikethrough) => {
                push_target(&mut in_heading, &mut body, "<del>", "")
            }
            Event::End(TagEnd::Strikethrough) => {
                push_target(&mut in_heading, &mut body, "</del>", "")
            }
            Event::Start(Tag::Link {
                dest_url,
                link_type,
                title,
                ..
            }) => {
                // CommonMark email autolinks carry the bare address. Treating
                // them as a relative path breaks links on export to a new folder.
                let safe_url = if link_type == LinkType::Email {
                    format!("mailto:{dest_url}")
                } else {
                    target.href(&dest_url)
                };
                let tag = link_tag(&safe_url, &title);
                push_target(&mut in_heading, &mut body, &tag, "");
            }
            Event::End(TagEnd::Link) => push_target(&mut in_heading, &mut body, "</a>", ""),
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                in_image = Some(ExportImage {
                    src: dest_url.to_string(),
                    title: (!title.is_empty()).then(|| title.to_string()),
                    ..Default::default()
                });
            }
            Event::Start(Tag::FootnoteDefinition(label)) => footnotes.begin(&label, body.len()),
            Event::End(TagEnd::FootnoteDefinition) => footnotes.finish(&mut body),
            Event::FootnoteReference(label) => {
                let (n, occurrence) = footnotes.reference(&label);
                let reference =
                    format!("<sup id=\"fnref:{n}:{occurrence}\"><a href=\"#fn:{n}\">{n}</a></sup>");
                push_target(&mut in_heading, &mut body, &reference, "");
            }
            Event::Text(text) => {
                super::highlight_runs(&text, |run, highlighted| {
                    let mut esc = escape_html(run);
                    if highlighted {
                        esc = format!("<mark>{esc}</mark>");
                    }
                    push_target(&mut in_heading, &mut body, &esc, run);
                });
            }
            Event::Html(html) => {
                html_block += 1;
                let (fragment, partial) =
                    target.block(&html, |image| render_image(image, &mut images));
                if partial {
                    images.warnings.push(if opts.english {
                        format!("HTML block {html_block} contains unsupported media or excessive nesting. Check the exported content.")
                    } else {
                        format!("第 {html_block} 个 HTML 块含不支持的媒体或嵌套过深，请检查导出结果。")
                    });
                }
                disclosures.append(&html, &fragment, &mut body);
            }
            Event::InlineHtml(html) => {
                if let Some(image) = ExportImage::from_html(&html) {
                    push_target(
                        &mut in_heading,
                        &mut body,
                        &render_image(&image, &mut images),
                        &image.alt,
                    );
                } else {
                    let tag = tags.render(&html, target);
                    push_target(&mut in_heading, &mut body, &tag, "");
                }
            }
            Event::Code(code) => {
                let html = format!("<code>{}</code>", escape_html(&code));
                push_target(&mut in_heading, &mut body, &html, &code);
            }
            Event::InlineMath(latex) => {
                let mml = latex_to_mathml(&latex, false);
                let inline = format!("<span class=\"math-inline\">{mml}</span>");
                push_target(&mut in_heading, &mut body, &inline, &latex);
            }
            Event::DisplayMath(latex) => {
                // Display math can occur inside a paragraph, heading or table
                // cell. A div implicitly closes the paragraph in HTML parsers.
                let mml = latex_to_mathml(&latex, true);
                let block = format!("<span class=\"math-block\">{mml}</span>");
                push_target(&mut in_heading, &mut body, &block, &latex);
            }
            Event::SoftBreak => push_target(&mut in_heading, &mut body, "\n", " "),
            Event::HardBreak => push_target(&mut in_heading, &mut body, "<br />\n", " "),
            Event::Rule => body.push_str("<hr />\n"),
            _ => {}
        }
    }

    if !footnotes.notes.is_empty() {
        let notes = if opts.english { "Footnotes" } else { "脚注" };
        body.push_str(&format!(
            "<section class=\"footnotes\" aria-label=\"{notes}\"><hr /><ol>\n"
        ));
        for (i, note) in footnotes.notes.iter().enumerate() {
            let n = i + 1;
            body.push_str(&format!("<li id=\"fn:{n}\">"));
            body.push_str(&note.body);
            for occurrence in 1..=note.references {
                let label = if opts.english {
                    format!("Back to footnote {n}, reference {occurrence}")
                } else {
                    format!("返回脚注 {n} 的第 {occurrence} 处引用")
                };
                body.push_str(&format!(
                    " <a href=\"#fnref:{n}:{occurrence}\" aria-label=\"{label}\">↩</a>"
                ));
            }
            body.push_str("</li>\n");
        }
        body.push_str("</ol></section>\n");
    }
    let navigation = reader_navigation(&toc, opts.english);
    let layout = if toc.is_empty() {
        "reader"
    } else {
        "reader with-toc"
    };
    if !toc.is_empty() {
        let back = if opts.english {
            "Back to top"
        } else {
            "返回顶部"
        };
        body.push_str(&format!(
            "<footer><a href=\"#mt:top\"><span aria-hidden=\"true\">↑</span> {back}</a></footer>\n"
        ));
    }

    let bg = hex_color(palette.paper);
    let surface = hex_color(palette.surface);
    let fg = hex_color(palette.ink);
    let muted = hex_color(palette.muted);
    let accent = hex_color(palette.accent);
    let border = hex_color(palette.border);

    let html_lang = if opts.english { "en" } else { "zh-CN" };
    let scheme = if palette.dark { "dark" } else { "light" };
    let favicon = app_favicon_data_uri();

    let header = format!(
        r#"<!DOCTYPE html>
<html lang="{html_lang}">
<head>
<meta charset="utf-8" />
<meta name="referrer" content="no-referrer" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>{title}</title>
<link rel="icon" type="image/svg+xml" href="{favicon}" />
<style>
:root {{
  color-scheme: {scheme};
  --bg: {bg};
  --surface: {surface};
  --fg: {fg};
  --muted: {muted};
  --accent: {accent};
  --border: {border};
}}
{css}
</style>
</head>
<body id="mt:top">
<div class="{layout}">
{navigation}<main id="mt:content" tabindex="-1">
"#,
        title = escape_html(opts.title),
        css = include_str!("reader.css"),
    );
    // Reuse the body allocation. Interpolating it into the template can
    // duplicate hundreds of MiB while exporting a photo-heavy document.
    const END: &str = "</main>\n</div>\n</body>\n</html>\n";
    body.reserve_exact(header.len() + END.len());
    body.insert_str(0, &header);
    body.push_str(END);
    if links.unresolved.get() {
        images.warnings.push(if opts.english {
            "Could not rebase local links. Original links were kept. Export to an existing folder on the same drive.".into()
        } else {
            "无法重算本地链接，已保留原链接。请导出到同一盘符下的已有目录。".into()
        });
    }
    HtmlExportResult {
        html: body,
        warnings: images.warnings,
    }
}

/// One outline for every viewport. Native details, links and focus targets
/// keep the document navigable offline, even with scripting disabled.
fn reader_navigation(toc: &[(u8, String, String)], english: bool) -> String {
    let Some(first_level) = toc.iter().map(|(level, ..)| *level).min() else {
        return String::new();
    };
    let (heading, skip) = if english {
        ("Table of Contents", "Skip to content")
    } else {
        ("目录", "跳到正文")
    };
    // Colons never occur in generated Markdown slugs.
    let mut nav = format!(
        "<a class=\"skip\" href=\"#mt:content\">{skip}</a>\n\
         <nav aria-label=\"{heading}\"><details class=\"toc\" open>\
         <summary>{heading}</summary><ul>\n"
    );
    for (level, id, title) in toc {
        let depth = level - first_level;
        nav.push_str(&format!(
            "<li style=\"--depth:{depth}\"><a href=\"#{id}\">{}</a></li>\n",
            escape_html(title)
        ));
    }
    nav.push_str("</ul></details></nav>\n");
    nav
}

fn push_target(
    in_heading: &mut Option<(u8, String, String)>,
    body: &mut String,
    html_text: &str,
    plain_text: &str,
) {
    if let Some((_, html_buf, plain_buf)) = in_heading.as_mut() {
        html_buf.push_str(html_text);
        plain_buf.push_str(plain_text);
    } else {
        body.push_str(html_text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simple_export(md: &str) -> String {
        export_to_html(
            md,
            HtmlExportOptions {
                title: "Test",
                palette: ExportPalette::default(),
                light_print: false,
                show_toc: true,
                english: false,
                base_dir: None,
                inline_local_images: false,
                highlight_code: None,
                render_mermaid: None,
            },
        )
    }

    #[test]
    fn reader_navigation_is_localized_and_does_not_collide_with_document_slugs() {
        let html = simple_export("## mt:top\n\n### 章节 A\n\n###### 章节 A\n\n## mt:content");
        assert!(html.contains(r##"href="#mt:content">跳到正文</a>"##));
        assert!(html.contains(r#"<nav aria-label="目录">"#));
        assert!(html.contains(r##"style="--depth:0"><a href="#mttop""##));
        assert!(html.contains(r##"style="--depth:4"><a href="#章节-a-1""##));
        for id in ["mt:top", "mt:content", "mttop", "mtcontent"] {
            assert_eq!(html.matches(&format!("id=\"{id}\"")).count(), 1);
        }
        assert!(html.contains("返回顶部"));
        assert!(!html.contains("<script"));
        let plain = simple_export("A short note.");
        assert!(!plain.contains("<nav"));
        assert!(!plain.contains("<footer"));
    }

    #[test]
    fn long_code_can_be_wrapped_without_modifying_its_source() {
        let html = simple_export(
            "~~~lang\nif a < b { println!(\"hello from a long line\"); }\n~~~\n\n~~~\nx\n~~~",
        );
        assert_eq!(html.matches(r#"class="code-wrap""#).count(), 1);
        assert!(html.contains("自动换行"));
        assert!(html.contains("if a &lt; b { println!(&quot;hello from a long line&quot;); }\n"));
        assert!(html.contains("<pre><code>x\n</code></pre>"));
    }

    #[test]
    fn mathml_keeps_accents_text_and_display_math_inside_its_parent() {
        let html = simple_export(r#"The mean $\bar{x}$ is $$\frac{a+b}{2}\text{ A&B < 3}$$ here."#);
        assert!(html.contains(r#"<mover accent="true"><mrow><mi>x</mi></mrow><mo>¯</mo></mover>"#));
        assert!(html.contains(r#"<span class="math-block"><math"#));
        assert!(html.contains("<mtext> A&amp;B &lt; 3</mtext></math></span> here.</p>"));
        assert!(!html.contains("<p><div"));
        let formula = format!("{}x < y{}", "{".repeat(128), "}".repeat(128));
        let math = latex_to_mathml(&formula, false);
        assert!(math.contains("x &lt; y"));
        assert_eq!(
            math.matches("<mrow>").count(),
            math.matches("</mrow>").count()
        );
    }

    #[test]
    fn nested_alt_and_empty_headings_do_not_break_navigation() {
        let html = simple_export("#\n\n## ![Map ![inset](inner.png) end|240](outer.png)\n");
        assert!(html.contains(r#"alt="Map inset end" width="240""#));
        assert!(!html.contains("inner.png"));
        assert!(html.contains(r##"href="#map-inset-end""##));
        assert!(!html.contains(r##"href="#sec-1""##));
    }

    #[test]
    fn repeated_notes_keep_formatted_content_and_distinct_backlinks() {
        let html = simple_export("One[^ref] two[^ref].\n\n[^ref]: **See** $x^\\alpha$.");
        assert_eq!(html.matches("href=\"#fn:1\"").count(), 2);
        assert_eq!(html.matches("id=\"fn:1\"").count(), 1);
        for i in 1..=2 {
            assert!(html.contains(&format!("id=\"fnref:1:{i}\"")));
            assert!(html.contains(&format!("href=\"#fnref:1:{i}\"")));
        }
        assert_eq!(html.matches("<strong>See</strong>").count(), 1);
        assert!(html.contains("<msup><mi>x</mi><mrow><mi>&alpha;</mi></mrow></msup>"));
    }

    #[test]
    fn fragments_use_distinct_unicode_heading_ids_even_with_suffix_collisions() {
        let html = simple_export(
            "[Jump](#%E4%B8%AD%E6%96%87-A-1)\n\n# 中文 **A**\n\n# 中文 A\n\n# 中文 A-1\n\n# 中文 A",
        );
        for id in ["中文-a", "中文-a-1", "中文-a-1-1", "中文-a-2"] {
            assert_eq!(html.matches(&format!("id=\"{id}\"")).count(), 1);
            assert!(html.contains(&format!("href=\"#{id}\"")));
        }
        assert!(html.contains("href=\"#中文-a-1\">Jump</a>"));
    }

    #[test]
    fn markdown_image_sizes_set_only_width_and_keep_the_caption_clean() {
        let html = simple_export(
            r#"![|640](one.png)

![图注|640](two.png "标题")

# 示意 ![**图注**|640x480](three.png)"#,
        );
        assert!(html.contains(r#"<img src="one.png" alt="" width="640" loading="lazy" />"#));
        assert!(html.contains(r#"<img src="two.png" alt="图注" title="标题" width="640""#));
        assert!(html.contains(r#"<img src="three.png" alt="图注" width="640" loading="lazy" />"#));
        assert!(!html.contains("|640"));
        assert!(html.contains("href=\"#示意-图注\""));
    }

    #[test]
    fn image_size_syntax_respects_html_attributes_and_url_restrictions() {
        let html = simple_export(
            r#"![图注|640x0](bad.png)

![图注|640](javascript:evil)

<img src="raw.png" alt="图注|640" width="120" />"#,
        );
        assert!(html.contains(r#"<img src="bad.png" alt="图注|640x0" loading="lazy" />"#));
        assert!(html.contains(r#"<span class="missing-image">图片不可用 · 图注</span>"#));
        assert!(!html.contains(r#"<img src="""#));
        assert!(!html.contains("javascript:evil"));
        assert!(html.contains(r#"<img src="raw.png" alt="图注|640" width="120""#));
    }

    #[test]
    fn styled_images_keep_only_allowed_attributes_and_schemes() {
        let html = simple_export(
            r#"<p align="right"><img src="photo.png" width="480" alt="a &amp; b" title="&quot;ok&quot;" onerror="alert(1)" /></p>

<img src="javascript:alert(1)" onload="alert(1)" />"#,
        );
        assert!(html.contains("text-align:right"));
        assert!(html.contains(
            r#"<img src="photo.png" alt="a &amp; b" title="&quot;ok&quot;" width="480""#
        ));
        assert!(!html.contains("alert(1)"));
    }

    #[test]
    fn html_export_renders_toc_mathml_and_escapes_scripts() {
        let md = "# 标题 <script>\n\n公式 $a + b$ 与块公式：\n\n$$\n\\frac{x}{y}\n$$\n\n> [!NOTE]\n> 提示内容\n";
        let html = export_to_html(
            md,
            HtmlExportOptions {
                title: "Doc <1>",
                palette: ExportPalette::default(),
                light_print: false,
                show_toc: true,
                english: false,
                base_dir: None,
                inline_local_images: false,
                highlight_code: None,
                render_mermaid: None,
            },
        );
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("<mfrac>"));
        assert!(html.contains("callout-note"));
        assert!(html.contains("目录"));
    }

    #[test]
    fn html_export_blocks_javascript_links() {
        let md = "[bad1](javascript:alert(1)) [bad2](  JaVaScRiPt:alert(2) ) [ok](https://example.com) [rel](docs/guide.html#s1)";
        let html = export_to_html(
            md,
            HtmlExportOptions {
                title: "Safety",
                palette: ExportPalette::default(),
                light_print: false,
                show_toc: true,
                english: false,
                base_dir: None,
                inline_local_images: false,
                highlight_code: None,
                render_mermaid: None,
            },
        );
        assert!(!html.to_ascii_lowercase().contains("javascript:"));
        assert!(html.contains("href=\"https://example.com\""));
        assert!(html.contains("href=\"docs/guide.html#s1\""));
    }

    #[test]
    fn html_export_renders_superscript_and_subscript_mathml() {
        let md = "Inline $x^2 + a_i^n$ here.";
        let html = export_to_html(
            md,
            HtmlExportOptions {
                title: "Math",
                palette: ExportPalette::default(),
                light_print: false,
                show_toc: true,
                english: false,
                base_dir: None,
                inline_local_images: false,
                highlight_code: None,
                render_mermaid: None,
            },
        );
        assert!(html.contains("<msup><mi>x</mi><mrow><mn>2</mn></mrow></msup>"));
        assert!(html.contains(
            "<msubsup><mi>a</mi><mrow><mi>i</mi></mrow><mrow><mi>n</mi></mrow></msubsup>"
        ));
    }

    #[test]
    fn only_temporary_previews_can_embed_when_link_rebasing_is_impossible() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("map.svg"), "<svg/>").unwrap();
        // A missing output directory exercises the same unavailable relative
        // path as a Windows temporary directory on another volume.
        let dest = root.path().join("other-drive/note.html");
        let render = |preview| {
            export_html(
                "![Map](map.svg)",
                HtmlExportOptions {
                    title: "Map",
                    palette: ExportPalette::default(),
                    light_print: false,
                    english: true,
                    base_dir: Some(root.path()),
                    inline_local_images: false,
                    show_toc: false,
                    highlight_code: None,
                    render_mermaid: None,
                },
                Some(HtmlFile {
                    path: &dest,
                    preview,
                }),
            )
        };
        let preview = render(true);
        assert!(preview.warnings.is_empty());
        assert!(preview.html.contains("data:image/svg+xml;base64,PHN2Zy8+"));
        assert!(!preview.html.contains("file:///"));
        let linked = render(false);
        assert_eq!(linked.warnings.len(), 1);
        assert!(linked.warnings[0].contains("same drive"));
        assert!(linked.html.contains("Image unavailable · Map"));
        assert!(!linked.html.contains(r#"src="map.svg""#));
        assert!(!linked.html.contains("PHN2Zy8+"));
    }

    #[test]
    fn repeated_inlined_images_share_a_budget_and_fall_back_to_the_right_folder() {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("out");
        fs::create_dir(&output).unwrap();
        fs::write(root.path().join("map.svg"), "<svg/>").unwrap();
        fs::write(root.path().join("tiny.png"), [0x89]).unwrap();
        let links = RelativeLinks {
            prefix: Some("../".into()),
            unresolved: std::cell::Cell::new(false),
        };
        let mut images = ImageResolver {
            base_dir: Some(root.path()),
            output_dir: Some(output.canonicalize().unwrap()),
            links: &links,
            inline: true,
            remaining_bytes: 7,
            preview_fallback: false,
            english: true,
            warnings: Vec::new(),
        };
        assert_eq!(
            images.resolve("map.svg#here").as_deref(),
            Some("data:image/svg+xml;base64,PHN2Zy8+#here")
        );
        assert_eq!(
            images.resolve("map.svg#there").as_deref(),
            Some("../map.svg#there")
        );
        assert_eq!(images.warnings.len(), 1);
        assert!(images.warnings[0].contains("256 MiB"));
        assert_eq!(
            images.resolve("tiny.png").as_deref(),
            Some("data:image/png;base64,iQ==")
        );
        assert_eq!(images.remaining_bytes, 0);
        // No destination to fall back to, as in a merged document.
        images.output_dir = None;
        assert_eq!(images.resolve("map.svg"), None);
        assert_eq!(images.warnings.len(), 2);
    }

    #[test]
    fn html_export_confines_inlined_images_to_base_dir() {
        let root = tempfile::tempdir().unwrap();
        let doc_dir = root.path().join("docs");
        fs::create_dir_all(&doc_dir).unwrap();
        let outside = root.path().join("secret.png");
        let inside = doc_dir.join("my pic.png");
        fs::write(&outside, b"\x89PNG\r\n\x1a\noutside").unwrap();
        fs::write(&inside, b"\x89PNG\r\n\x1a\ninside").unwrap();

        let md = "![out](../secret.png)\n\n![in](my%20pic.png)\n";
        let html = export_to_html(
            md,
            HtmlExportOptions {
                title: "Img",
                palette: ExportPalette::default(),
                light_print: false,
                show_toc: true,
                english: false,
                base_dir: Some(&doc_dir),
                inline_local_images: true,
                highlight_code: None,
                render_mermaid: None,
            },
        );
        assert!(
            !html.contains("b3V0c2lkZQ=="),
            "outside image must not inline"
        );
        assert!(
            html.contains("data:image/png;base64,"),
            "percent-encoded local image should inline"
        );
    }

    #[test]
    fn html_export_respects_english_lang_and_sanitizes_image_schemes() {
        let md = "# English Heading\n\n![bad](javascript:alert(1))\n";
        let html = export_to_html(
            md,
            HtmlExportOptions {
                title: "EN Doc",
                palette: ExportPalette::default(),
                light_print: false,
                english: true,
                base_dir: None,
                inline_local_images: false,
                show_toc: true,
                highlight_code: None,
                render_mermaid: None,
            },
        );
        assert!(html.contains("<html lang=\"en\">"));
        assert!(html.contains("<summary>Table of Contents</summary>"));
        assert!(!html.to_ascii_lowercase().contains("javascript:"));
    }

    #[test]
    fn html_export_embeds_svg_favicon() {
        let html = export_to_html(
            "# Favicon Check",
            HtmlExportOptions {
                title: "Favicon",
                palette: ExportPalette::default(),
                light_print: false,
                english: true,
                base_dir: None,
                inline_local_images: false,
                show_toc: true,
                highlight_code: None,
                render_mermaid: None,
            },
        );
        assert!(
            html.contains(
                r#"<link rel="icon" type="image/svg+xml" href="data:image/svg+xml;base64,"#
            )
        );
    }

    #[test]
    fn html_export_can_omit_toc_when_disabled() {
        let html = export_to_html(
            "# Heading\n\nBody text",
            HtmlExportOptions {
                title: "No TOC",
                palette: ExportPalette::default(),
                light_print: false,
                english: true,
                base_dir: None,
                inline_local_images: false,
                show_toc: false,
                highlight_code: None,
                render_mermaid: None,
            },
        );
        assert!(!html.contains(r#"class="toc""#));
    }
}
