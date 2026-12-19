//! Offline standalone HTML5 exporter with MathML, callouts, TOC, and optional asset inlining.

use super::raw_html::{InlineTags, Target, coalesce_html};
use super::{ExportImage, ExportPalette, Footnotes, HighlightHook, MermaidHook, hex_color};
use crate::mv_core::markdown::github_heading_slug;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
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
    out
}

/// Convert common LaTeX expressions into clean native MathML markup.
pub fn latex_to_mathml(latex: &str, display: bool) -> String {
    let trimmed = latex.trim();
    let inner = convert_latex_tokens(trimmed);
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
    // Strip ASCII whitespace & control chars when inspecting any explicit scheme
    let compact: String = trimmed
        .chars()
        .filter(|c| !c.is_control() && !c.is_ascii_whitespace())
        .collect();
    let lower = compact.to_ascii_lowercase();
    if lower.starts_with('#') || lower.starts_with('/') {
        return trimmed.to_owned();
    }
    if let Some((scheme, _)) = lower.split_once(':') {
        // A colon after the first path component, '?' or '#' is not a scheme.
        if scheme.contains(['/', '?', '#']) || matches!(scheme, "http" | "https" | "mailto") {
            trimmed.to_owned()
        } else {
            "#".to_owned()
        }
    } else {
        trimmed.to_owned()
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

fn convert_latex_tokens(input: &str) -> String {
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
                        convert_latex_tokens(&num),
                        convert_latex_tokens(&den)
                    )
                }
                "sqrt" => {
                    let degree = super::root_degree(&chars, &mut i);
                    let (body, ni) = read_braced(&chars, i);
                    i = ni;
                    let body = convert_latex_tokens(&body);
                    if let Some(index) = degree {
                        let index = convert_latex_tokens(&index.iter().collect::<String>());
                        format!("<mroot><mrow>{body}</mrow><mrow>{index}</mrow></mroot>")
                    } else {
                        format!("<msqrt><mrow>{body}</mrow></msqrt>")
                    }
                }
                "sum" => "<mo>&sum;</mo>".to_owned(),
                "prod" => "<mo>&prod;</mo>".to_owned(),
                "int" => "<mo>&int;</mo>".to_owned(),
                "cup" => "<mo>∪</mo>".to_owned(),
                "cap" => "<mo>∩</mo>".to_owned(),
                "infty" => "<mi>&infin;</mi>".to_owned(),
                "alpha" => "<mi>&alpha;</mi>".to_owned(),
                "beta" => "<mi>&beta;</mi>".to_owned(),
                "gamma" => "<mi>&gamma;</mi>".to_owned(),
                "delta" => "<mi>&delta;</mi>".to_owned(),
                "theta" => "<mi>&theta;</mi>".to_owned(),
                "lambda" => "<mi>&lambda;</mi>".to_owned(),
                "mu" => "<mi>&mu;</mi>".to_owned(),
                "pi" => "<mi>&pi;</mi>".to_owned(),
                "sigma" => "<mi>&sigma;</mi>".to_owned(),
                "omega" => "<mi>&omega;</mi>".to_owned(),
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
                    convert_latex_tokens(&sub),
                    convert_latex_tokens(&sup)
                ));
            } else {
                let tag = if is_sup { "msup" } else { "msub" };
                atoms.push(format!(
                    "<{tag}>{base}<mrow>{}</mrow></{tag}>",
                    convert_latex_tokens(&arg)
                ));
            }
            continue;
        }

        if ch == '{' {
            let (grp, ni) = read_braced(&chars, i);
            i = ni;
            atoms.push(format!("<mrow>{}</mrow>", convert_latex_tokens(&grp)));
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

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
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
    out
}

fn app_favicon_data_uri() -> &'static str {
    static URI: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    URI.get_or_init(|| {
        let b64 = base64_encode(include_bytes!("../../assets/icons/marktype.svg"));
        format!("data:image/svg+xml;base64,{b64}")
    })
}

fn sanitize_img_src(raw: &str) -> String {
    let trimmed = raw.trim();
    let compact: String = trimmed
        .chars()
        .filter(|c| !c.is_control() && !c.is_ascii_whitespace())
        .collect();
    let lower = compact.to_ascii_lowercase();
    if let Some((scheme, _)) = lower.split_once(':') {
        let has_slash_before_colon = trimmed
            .find(':')
            .zip(trimmed.find('/'))
            .is_some_and(|(c, s)| s < c);
        if has_slash_before_colon
            || matches!(scheme, "http" | "https")
            || lower.starts_with("data:image/")
        {
            trimmed.to_owned()
        } else {
            String::new()
        }
    } else {
        trimmed.to_owned()
    }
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
    inline: bool,
    english: bool,
    warnings: Vec<String>,
}

impl<'a> ImageResolver<'a> {
    fn new(opts: &HtmlExportOptions<'a>, output_dir: Option<&Path>) -> Self {
        Self {
            base_dir: opts.base_dir,
            output_dir: output_dir.and_then(|dir| {
                let dir = if dir.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    dir
                };
                fs::canonicalize(dir).ok()
            }),
            inline: opts.inline_local_images,
            english: opts.english,
            warnings: Vec::new(),
        }
    }

    fn warn(&mut self, src: &str, en: &str, zh: &str) {
        self.warnings.push(if self.english {
            format!("Image not embedded ({en}): {src}")
        } else {
            format!("图片未嵌入（{zh}）：{src}")
        });
    }

    fn resolve(&mut self, raw_url: &str) -> String {
        let safe_url = sanitize_img_src(raw_url);
        if safe_url.is_empty() {
            self.warn(raw_url, "invalid source", "来源无效");
            return safe_url;
        }
        let lower = safe_url.to_ascii_lowercase();
        if lower.starts_with("data:image/") {
            return safe_url;
        }
        if lower.starts_with("https:") || lower.starts_with("http:") || lower.starts_with("//") {
            if self.inline {
                self.warn(&safe_url, "requires a network connection", "需要联网加载");
            }
            return safe_url;
        }
        if !self.inline && self.output_dir.is_none() {
            return safe_url;
        }
        let Some(candidate) = super::resolve_confined_local_image(&safe_url, self.base_dir) else {
            self.warn(
                &safe_url,
                "missing or outside the document folder",
                "文件不存在或超出文档目录",
            );
            return safe_url;
        };
        if self.inline {
            match embed_image(&candidate) {
                Ok(uri) => return uri,
                Err((en, zh)) => self.warn(&safe_url, en, zh),
            }
        }
        if let Some(dir) = &self.output_dir {
            if let Some(mut url) = relative_url(dir, &candidate) {
                if let Some(i) = safe_url.find(['?', '#']) {
                    url.push_str(&safe_url[i..]);
                }
                return url;
            }
            self.warn(
                &safe_url,
                "cannot rebase the link to the output directory",
                "无法按目标目录重算链接",
            );
        }
        safe_url
    }
}

fn embed_image(path: &Path) -> Result<String, (&'static str, &'static str)> {
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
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
    let too_large = ("over 8 MiB", "超过 8 MiB");
    let file = fs::File::open(path).map_err(|_| read_error)?;
    if file.metadata().map_err(|_| read_error)?.len() > MAX_BYTES {
        return Err(too_large);
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| read_error)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large);
    }
    Ok(format!("data:{mime};base64,{}", base64_encode(&bytes)))
}

fn render_image(image: &ExportImage, resolver: &mut ImageResolver<'_>) -> String {
    let url = resolver.resolve(&image.src);
    let mut img = format!(
        "<img src=\"{}\" alt=\"{}\"",
        escape_html(&url),
        escape_html(&image.alt)
    );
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

/// Export for a known destination so that any images that cannot be embedded
/// can still be referenced relative to the HTML file, not the original note.
pub fn export_to_html_with_report(
    source: &str,
    opts: HtmlExportOptions<'_>,
    output_path: &Path,
) -> HtmlExportResult {
    export_html(source, opts, output_path.parent())
}

fn export_html(
    source: &str,
    opts: HtmlExportOptions<'_>,
    output_dir: Option<&Path>,
) -> HtmlExportResult {
    let mut images = ImageResolver::new(&opts, output_dir);
    // Compute the URL from the exported file back to the note's folder once.
    // Keep the original href suffix intact, even for missing files or links
    // containing encoded path components, a query string, or a fragment.
    let prefix = match (output_dir, opts.base_dir) {
        (Some(_), Some(base)) => images
            .output_dir
            .as_deref()
            .zip(fs::canonicalize(base).ok())
            .and_then(|(out, base)| relative_url(out, &base)),
        _ => Some(String::new()),
    };
    let links = RelativeLinks {
        prefix,
        unresolved: std::cell::Cell::new(false),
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
    let mut heading_ids = HashMap::new();
    let mut footnotes = Footnotes::default();

    let mut tags = InlineTags::default();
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
                                body.push_str("<div class=\"mermaid-card\">");
                                body.push_str(&svg);
                                body.push_str("</div>\n");
                                continue;
                            }
                            Err(warning) => images.warnings.push(warning),
                        }
                    }
                    if let Some(hl) = opts.highlight_code {
                        body.push_str("<div class=\"code-card\">");
                        if !lang.is_empty() {
                            body.push_str("<div class=\"code-lang\">");
                            body.push_str(&escape_html(&lang));
                            body.push_str("</div>");
                        }
                        body.push_str(&hl(&lang, &code_buf));
                        body.push_str("</div>\n");
                    } else {
                        body.push_str("<pre><code>");
                        body.push_str(&escape_html(&code_buf));
                        body.push_str("</code></pre>\n");
                    }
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
                Event::Text(t) | Event::Code(t) => {
                    image.alt.push_str(&t);
                }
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
                    toc.push((lvl, id.clone(), plain));
                    body.push_str(&format!("<h{lvl} id=\"{id}\">{html_inner}</h{lvl}>\n"));
                }
            }
            Event::Start(Tag::Paragraph) => body.push_str("<p>"),
            Event::End(TagEnd::Paragraph) => body.push_str("</p>\n"),
            Event::Start(Tag::BlockQuote(kind)) => {
                if let Some(k) = kind {
                    let cls = match k {
                        BlockQuoteKind::Note => "note",
                        BlockQuoteKind::Tip => "tip",
                        BlockQuoteKind::Important => "important",
                        BlockQuoteKind::Warning => "warning",
                        BlockQuoteKind::Caution => "caution",
                    };
                    body.push_str(&format!(
                        "<blockquote class=\"callout callout-{cls}\"><div class=\"callout-title\">{}</div>",
                        cls.to_ascii_uppercase()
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
            Event::Start(Tag::Link { dest_url, .. }) => {
                let safe_url = target.href(&dest_url);
                let tag = format!("<a href=\"{}\">", escape_html(&safe_url));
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
                body.push_str(&fragment);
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
                push_target(&mut in_heading, &mut body, &mml, &latex);
            }
            Event::DisplayMath(latex) => {
                body.push_str("<div class=\"math-block\">");
                body.push_str(&latex_to_mathml(&latex, true));
                body.push_str("</div>\n");
            }
            Event::SoftBreak => push_target(&mut in_heading, &mut body, "\n", " "),
            Event::HardBreak => push_target(&mut in_heading, &mut body, "<br />\n", " "),
            Event::Rule => body.push_str("<hr />\n"),
            _ => {}
        }
    }

    if !footnotes.notes.is_empty() {
        body.push_str("<section class=\"footnotes\"><hr /><ol>\n");
        for (i, note) in footnotes.notes.iter().enumerate() {
            let n = i + 1;
            body.push_str(&format!("<li id=\"fn:{n}\">"));
            body.push_str(&note.body);
            for occurrence in 1..=note.references {
                body.push_str(&format!(" <a href=\"#fnref:{n}:{occurrence}\">↩</a>"));
            }
            body.push_str("</li>\n");
        }
        body.push_str("</ol></section>\n");
    }
    let toc_html = if !opts.show_toc || toc.is_empty() {
        String::new()
    } else {
        let toc_heading = if opts.english {
            "Table of Contents"
        } else {
            "目录"
        };
        let mut t = format!("<details class=\"toc\"><summary>{toc_heading}</summary><ul>\n");
        for (lvl, id, title) in &toc {
            t.push_str(&format!(
                "<li class=\"toc-l{lvl}\"><a href=\"#{id}\">{}</a></li>\n",
                escape_html(title)
            ));
        }
        t.push_str("</ul></details>\n");
        t
    };

    let bg = hex_color(palette.paper);
    let surface = hex_color(palette.surface);
    let fg = hex_color(palette.ink);
    let muted = hex_color(palette.muted);
    let accent = hex_color(palette.accent);
    let border = hex_color(palette.border);

    let html_lang = if opts.english { "en" } else { "zh-CN" };
    let favicon = app_favicon_data_uri();

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="{html_lang}">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>{title}</title>
<link rel="icon" type="image/svg+xml" href="{favicon}" />
<style>
:root {{
  --bg: {bg};
  --surface: {surface};
  --fg: {fg};
  --muted: {muted};
  --accent: {accent};
  --border: {border};
}}
* {{ box-sizing: border-box; }}
body {{
  margin: 0;
  padding: 40px 24px 72px;
  background: var(--bg);
  color: var(--fg);
  font-family: "Segoe UI", "Microsoft YaHei", -apple-system, BlinkMacSystemFont, sans-serif;
  line-height: 1.75;
}}
main {{ max-width: 780px; margin: 0 auto; }}
h1, h2, h3, h4 {{ line-height: 1.3; margin-top: 1.6em; margin-bottom: 0.6em; }}
a {{ color: var(--accent); text-decoration: none; }}
a:hover {{ text-decoration: underline; }}
code {{ background: var(--surface); padding: 2px 5px; border-radius: 4px; font-family: Consolas, monospace; font-size: 0.9em; }}
.code-card, pre {{ background: var(--surface); border: 1px solid var(--border); border-radius: 8px; padding: 14px 16px; overflow-x: auto; margin: 16px 0; }}
.code-lang {{ font-size: 11px; color: var(--muted); text-transform: uppercase; margin-bottom: 6px; }}
blockquote {{ margin: 16px 0; padding: 8px 16px; border-left: 3px solid var(--accent); color: var(--muted); background: var(--surface); border-radius: 0 6px 6px 0; }}
.callout-title {{ font-weight: 700; font-size: 12px; margin-bottom: 4px; color: var(--accent); }}
.table-wrap {{ overflow-x: auto; margin: 16px 0; }}
table {{ width: 100%; border-collapse: collapse; }}
th, td {{ border: 1px solid var(--border); padding: 8px 12px; }}
th {{ background: var(--surface); font-weight: 600; }}
img {{ max-width: 100%; border-radius: 6px; }}
.math-block, .mermaid-card {{ overflow-x: auto; padding: 12px 0; text-align: center; }}
.toc {{ background: var(--surface); border: 1px solid var(--border); border-radius: 8px; padding: 10px 16px; margin-bottom: 24px; }}
.toc ul {{ margin: 8px 0 0; padding-left: 18px; }}
.toc-l2 {{ margin-left: 12px; }}
.toc-l3 {{ margin-left: 24px; }}
hr {{ border: none; border-top: 1px solid var(--border); margin: 24px 0; }}
@media print {{ body {{ padding: 0; }} }}
</style>
</head>
<body>
<main>
{toc_html}{body}</main>
</body>
</html>
"#,
        title = escape_html(opts.title),
    );
    if links.unresolved.get() {
        images.warnings.push(if opts.english {
            "Could not rebase local links. Original links were kept. Export to an existing folder on the same drive.".into()
        } else {
            "无法重算本地链接，已保留原链接。请导出到同一盘符下的已有目录。".into()
        });
    }
    HtmlExportResult {
        html,
        warnings: images.warnings,
    }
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
        assert!(html.contains(r#"<img src="" alt="图注" width="640""#));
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
