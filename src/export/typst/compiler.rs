//! Markdown -> Typst AST compiler with strict escaping, math translation,
//! local asset copying, and Mermaid SVG embedding.

use super::frontmatter::strip_frontmatter;
use crate::export::raw_html::{InlineTags, Target, coalesce_html};
use crate::export::{ExportImage, Footnotes, MermaidHook};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct CompiledTypst {
    pub body: String,
    pub warnings: Vec<String>,
    pub(super) omitted_title: bool,
}

/// Escape text inside normal Typst markup so arbitrary Markdown symbols never inject Typst code.
pub fn escape_typst_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '#' => out.push_str("\\#"),
            '$' => out.push_str("\\$"),
            '*' => out.push_str("\\*"),
            '_' => out.push_str("\\_"),
            '`' => out.push_str("\\`"),
            '<' => out.push_str("\\<"),
            '>' => out.push_str("\\>"),
            '@' => out.push_str("\\@"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            '~' => out.push_str("\\~"),
            '=' => out.push_str("\\="),
            '/' => out.push_str("\\/"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escape normal Typst text while translating balanced `==highlight==` spans to `#highlight[...]`.
fn escape_typst_text_with_highlights(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    crate::export::highlight_runs(s, |text, highlighted| {
        if highlighted {
            out.push_str("#highlight[");
        }
        out.push_str(&escape_typst_text(text));
        if highlighted {
            out.push(']');
        }
    });
    out
}

/// Escape text inside a Typst double-quoted string literal `"..."`.
pub fn escape_typst_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Convert common LaTeX math syntax into clean Typst math syntax.
pub fn latex_to_typst_math(latex: &str) -> String {
    let chars: Vec<char> = latex.trim().chars().collect();
    let mut expr = convert_math_tokens(&chars, 0, chars.len());
    expr.truncate(expr.trim_end().len());
    expr
}

fn convert_math_tokens(chars: &[char], mut i: usize, end: usize) -> String {
    let mut out = String::new();
    while i < end {
        let ch = chars[i];
        if ch == '\\' {
            i += 1;
            let start = i;
            while i < end && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let cmd: String = chars[start..i].iter().collect();
            // A LaTeX backslash ends the previous identifier. Typst needs a separator.
            if !cmd.is_empty() && out.ends_with(char::is_alphanumeric) {
                out.push(' ');
            }
            match cmd.as_str() {
                "frac" | "dfrac" | "tfrac" => {
                    let (num, ni) = read_math_group(chars, i, end);
                    let (den, di) = read_math_group(chars, ni, end);
                    i = di;
                    out.push_str(&format!("(({num}) / ({den}))"));
                }
                "sqrt" => {
                    let degree = crate::export::root_degree(&chars[..end], &mut i);
                    let (arg, ni) = read_math_group(chars, i, end);
                    i = ni;
                    if let Some(index) = degree {
                        let index = convert_math_tokens(index, 0, index.len());
                        out.push_str(&format!("root({index},{arg})"));
                    } else {
                        out.push_str(&format!("sqrt({arg})"));
                    }
                }
                "text" | "mathrm" | "mathbf" => {
                    let (arg, ni) = read_raw_math_group(chars, i, end);
                    i = ni;
                    out.push('"');
                    out.push_str(&escape_typst_string(&arg));
                    out.push('"');
                }
                "cdot" => out.push_str("dot.c "),
                "times" => out.push_str("times "),
                "leq" => out.push_str("<= "),
                "geq" => out.push_str(">= "),
                "neq" => out.push_str("!= "),
                "approx" => out.push_str("approx "),
                "to" | "rightarrow" => out.push_str("-> "),
                "leftarrow" => out.push_str("<- "),
                "infty" => out.push_str("infinity "),
                "sum" => out.push_str("sum "),
                "prod" => out.push_str("product "),
                "int" => out.push_str("integral "),
                "cup" => out.push_str("union "),
                "cap" => out.push_str("inter "),
                "alpha" | "beta" | "gamma" | "delta" | "epsilon" | "theta" | "lambda" | "mu"
                | "pi" | "sigma" | "omega" | "Delta" | "Sigma" | "Omega" | "forall" | "exists"
                | "in" | "subset" | "partial" | "nabla" | "sin" | "cos" | "tan" | "log" | "ln"
                | "lim" | "max" | "min" | "exp" => {
                    out.push_str(&cmd);
                    out.push(' ');
                }
                "pm" => out.push_str("plus.minus "),
                "mp" => out.push_str("minus.plus "),
                "div" => out.push_str("div "),
                "notin" => out.push_str("in.not "),
                "subseteq" => out.push_str("subset.eq "),
                "left" | "right" => {}
                "" => {
                    if i < end {
                        let esc = chars[i];
                        if esc == '\\' {
                            out.push_str(" \\ ");
                        } else if esc == '{' || esc == '}' {
                            out.push(esc);
                        } else if esc == '#' || esc == '$' {
                            out.push('\\');
                            out.push(esc);
                        } else if esc == '"' {
                            out.push_str("\"\\\"\"");
                        } else {
                            out.push('\\');
                            out.push(esc);
                        }
                        i += 1;
                    }
                }
                other => {
                    out.push('"');
                    out.push_str(&escape_typst_string(other));
                    out.push_str("\" ");
                }
            }
            continue;
        }
        if ch == '{' {
            let (grp, ni) = read_math_group(chars, i, end);
            i = ni;
            out.push('(');
            out.push_str(&grp);
            out.push(')');
            continue;
        }
        if ch.is_ascii_alphabetic() {
            let start = i;
            while i < end && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            if ident.len() == 1
                || matches!(
                    ident.as_str(),
                    "sin"
                        | "cos"
                        | "tan"
                        | "sec"
                        | "csc"
                        | "cot"
                        | "sinh"
                        | "cosh"
                        | "tanh"
                        | "arcsin"
                        | "arccos"
                        | "arctan"
                        | "log"
                        | "ln"
                        | "exp"
                        | "lim"
                        | "max"
                        | "min"
                        | "sup"
                        | "inf"
                        | "det"
                        | "dim"
                        | "gcd"
                        | "mod"
                        | "deg"
                        | "arg"
                        | "ker"
                        | "hom"
                )
            {
                out.push_str(&ident);
            } else {
                out.push('"');
                out.push_str(&ident);
                out.push('"');
            }
            continue;
        }
        if ch == '#' || ch == '$' {
            out.push('\\');
            out.push(ch);
        } else if ch == '/' && i + 1 < end && matches!(chars[i + 1], '/' | '*') {
            out.push_str("\\/");
        } else if ch == '*' && i + 1 < end && chars[i + 1] == '/' {
            out.push_str("\\*");
        } else if ch == '"' {
            out.push_str("\"\\\"\"");
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

fn read_math_group(chars: &[char], mut i: usize, end: usize) -> (String, usize) {
    while i < end && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= end {
        return (String::new(), i);
    }
    if chars[i] != '{' {
        let s = if chars[i] == '\\' {
            let start = i;
            i += 1;
            while i < end && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            convert_math_tokens(chars, start, i)
        } else {
            let c = chars[i];
            i += 1;
            if c == '#' || c == '$' {
                format!("\\{c}")
            } else if c == '/' && i < end && matches!(chars[i], '/' | '*') {
                "\\/".to_owned()
            } else if c == '*' && i < end && chars[i] == '/' {
                "\\*".to_owned()
            } else if c == '"' {
                "\"\\\"\"".to_owned()
            } else {
                c.to_string()
            }
        };
        return (s, i);
    }
    i += 1;
    let start = i;
    let mut depth = 1usize;
    while i < end && depth > 0 {
        if chars[i] == '{' {
            depth += 1;
        } else if chars[i] == '}' {
            depth -= 1;
            if depth == 0 {
                let inner = convert_math_tokens(chars, start, i);
                return (inner, i + 1);
            }
        }
        i += 1;
    }
    (convert_math_tokens(chars, start, end), end)
}

fn read_raw_math_group(chars: &[char], mut i: usize, end: usize) -> (String, usize) {
    while i < end && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= end {
        return (String::new(), i);
    }
    if chars[i] != '{' {
        let c = chars[i];
        return (c.to_string(), i + 1);
    }
    i += 1;
    let start = i;
    let mut depth = 1usize;
    while i < end && depth > 0 {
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
    (chars[start..end].iter().collect(), end)
}

struct ListFrame {
    next_number: Option<u64>,
    indent: usize,
    child_indent: usize,
    task_item: bool,
}

struct TableBuf {
    aligns: Vec<Alignment>,
    in_head: bool,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    cur_row: Vec<String>,
    cur_cell: String,
    cur_cell_width: usize,
    col_widths: Vec<usize>,
    in_cell: bool,
}

fn visual_text_width(s: &str) -> usize {
    s.chars()
        .map(|ch| {
            if ch.is_control() {
                0
            } else if ch.is_ascii() {
                1
            } else {
                2
            }
        })
        .sum()
}

fn compute_table_columns(cols: usize, col_widths: &[usize]) -> Vec<String> {
    let widths: Vec<usize> = (0..cols)
        .map(|c| col_widths.get(c).copied().unwrap_or(0).max(6))
        .collect();
    let total: usize = widths.iter().sum();
    // An auto column takes its intrinsic width before any fr columns get a
    // share. Mixing those units can leave a long identifier with zero width
    // on A5 or in a nested list. Let Typst shrink wide tables as a whole.
    // Three- and four-column comparison tables can usually span the measure.
    // Account for the fixed insets so the shortest headings still fit on A5.
    let comparison = matches!(cols, 3 | 4) && total <= 64;
    if cols <= 2 || (total > 45 && !comparison) || widths.iter().any(|&w| w > 20) {
        return vec!["auto".to_owned(); cols];
    }
    if widths.iter().all(|&w| w == widths[0]) {
        vec!["1fr".to_owned(); cols]
    } else {
        let inset = if comparison { 6 } else { 0 };
        widths
            .into_iter()
            .map(|w| format!("{}fr", w + inset))
            .collect()
    }
}

pub(in crate::export) fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
}

/// Share plain text between title inference, duplicate detection and link slugs.
/// Return whether the event introduced an image that a plain title would lose.
pub(in crate::export) fn append_heading_text(
    plain: &mut String,
    image_start: &mut Option<usize>,
    event: &Event<'_>,
) -> bool {
    match event {
        Event::Start(Tag::Image { .. }) => {
            *image_start = Some(plain.len());
            return true;
        }
        Event::End(TagEnd::Image) => {
            if let Some(start) = image_start.take() {
                let (caption, _) = crate::image_size::split_alt_size(&plain[start..]);
                plain.truncate(start + caption.len());
            }
        }
        // Editing an image's alignment or width can turn Markdown into an
        // inline HTML image. Its alt text is literal, including any pipes.
        Event::InlineHtml(html)
            if image_start.is_none()
                && let Some(image) = ExportImage::from_html(html) =>
        {
            plain.push_str(&image.alt);
            return true;
        }
        Event::Text(text) => crate::export::highlight_runs(text, |run, _| plain.push_str(run)),
        Event::Code(code) | Event::InlineMath(code) => plain.push_str(code),
        Event::SoftBreak | Event::HardBreak => plain.push(' '),
        _ => {}
    }
    false
}

/// The preflight and merge tools must use precisely the labels emitted by Typst.
pub(in crate::export) fn heading_slug(
    plain: &str,
    index: usize,
    counts: &mut HashMap<String, usize>,
) -> String {
    let mut base = crate::mv_core::markdown::github_heading_slug(plain);
    if base.is_empty() {
        base = format!("sec-{index}");
    }
    let mut slug = base.clone();
    let mut suffix = counts.get(&base).copied().unwrap_or(0);
    while counts.contains_key(&slug) {
        suffix += 1;
        slug = format!("{base}-{suffix}");
    }
    counts.insert(base, suffix);
    counts.entry(slug.clone()).or_default();
    slug
}

#[derive(Clone, Copy)]
pub(super) enum OpeningTitle<'a> {
    Keep,
    Auto(&'a str),
    Hide,
}

#[derive(Clone, Copy)]
pub(super) struct CompilerOptions<'a> {
    pub shift_headings: bool,
    pub english: bool,
    pub title: OpeningTitle<'a>,
    pub number_figures: bool,
}

// Only these literal names and a positive integer can become Typst syntax.
fn object_reference(fragment: &str) -> Option<String> {
    let (kind, index) = fragment.split_once('-')?;
    if !matches!(kind, "fig" | "tbl" | "eq") || !index.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = index.parse::<u32>().ok()?;
    (n > 0).then(|| format!("#mt-ref(\"{kind}\", {n})["))
}

struct HeadingScan {
    min_heading: u8,
    hide_title: bool,
    slug_to_idx: HashMap<String, usize>,
    referenced_headings: HashSet<usize>,
}

fn scan_headings_and_anchors(
    body_md: &str,
    md_opts: Options,
    shift_headings: bool,
    title: OpeningTitle<'_>,
) -> HeadingScan {
    let mut min_heading = u8::MAX;
    let mut slug_counts: HashMap<String, usize> = HashMap::new();
    let mut slug_to_idx: HashMap<String, usize> = HashMap::new();
    let mut candidate_slugs: Vec<String> = Vec::new();
    let mut heading_idx = 0usize;
    let mut in_heading = false;
    let mut heading_plain = String::new();
    let mut image_start = None;
    let mut hide_title = false;

    for (position, event) in Parser::new_ext(body_md, md_opts).enumerate() {
        if in_heading {
            let image = append_heading_text(&mut heading_plain, &mut image_start, &event);
            // Plain title text cannot preserve inline media or footnotes.
            if heading_idx == 1
                && matches!(title, OpeningTitle::Auto(_))
                && (image
                    || matches!(
                        event,
                        Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_)
                    ))
            {
                hide_title = false;
            }
        }
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                if position == 0 && level == HeadingLevel::H1 {
                    hide_title = !matches!(title, OpeningTitle::Keep);
                } else {
                    if level == HeadingLevel::H1 && matches!(title, OpeningTitle::Auto(_)) {
                        hide_title = false;
                    }
                    min_heading = min_heading.min(level as u8);
                }
                heading_idx += 1;
                in_heading = true;
                heading_plain.clear();
            }
            Event::End(TagEnd::Heading(level)) => {
                in_heading = false;
                if heading_idx == 1 {
                    if let OpeningTitle::Auto(text) = title {
                        hide_title &=
                            !text.trim().is_empty() && heading_plain.trim() == text.trim();
                    }
                    if !hide_title {
                        min_heading = min_heading.min(level as u8);
                    }
                }
                let slug = heading_slug(&heading_plain, heading_idx, &mut slug_counts);
                slug_to_idx.insert(slug, heading_idx);
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if let Some(frag) = dest_url.trim().strip_prefix('#') {
                    let slug = crate::mv_core::markdown::github_heading_slug(
                        &crate::export::percent_decode_path(frag),
                    );
                    if !slug.is_empty() {
                        candidate_slugs.push(slug);
                    }
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                let mut rest = html.as_ref();
                while let Some((_, after)) = rest.split_once('#') {
                    let end = after
                        .find(['"', '\'', ' ', '\t', '\r', '\n', '>', ')'])
                        .unwrap_or(after.len());
                    let frag = &after[..end];
                    if !frag.is_empty() {
                        let slug = crate::mv_core::markdown::github_heading_slug(
                            &crate::export::percent_decode_path(frag),
                        );
                        if !slug.is_empty() {
                            candidate_slugs.push(slug);
                        }
                    }
                    rest = &after[end..];
                }
            }
            _ => {}
        }
    }

    let mut referenced_headings = HashSet::new();
    for slug in candidate_slugs {
        if let Some(&idx) = slug_to_idx.get(&slug) {
            referenced_headings.insert(idx);
        }
    }

    HeadingScan {
        hide_title,
        min_heading: if shift_headings && min_heading != u8::MAX {
            min_heading
        } else {
            1
        },
        slug_to_idx,
        referenced_headings,
    }
}

pub fn compile_markdown_to_typst(
    markdown: &str,
    source_dir: Option<&Path>,
    assets_out_dir: &Path,
    shift_headings: bool,
    render_mermaid: Option<MermaidHook<'_>>,
) -> CompiledTypst {
    compile_markdown_to_typst_localized(
        markdown,
        source_dir,
        assets_out_dir,
        render_mermaid,
        CompilerOptions {
            shift_headings,
            english: true,
            title: OpeningTitle::Keep,
            number_figures: false,
        },
    )
}

pub(super) fn compile_markdown_to_typst_localized(
    markdown: &str,
    source_dir: Option<&Path>,
    assets_out_dir: &Path,
    render_mermaid: Option<MermaidHook<'_>>,
    options: CompilerOptions<'_>,
) -> CompiledTypst {
    let CompilerOptions {
        shift_headings,
        english,
        title,
        number_figures,
    } = options;
    let body_md = strip_frontmatter(markdown);
    let body_start = markdown.len() - body_md.len();
    let mut mermaid = crate::export::MermaidRenderer::new(markdown, render_mermaid, english);
    let md_opts = markdown_options();

    let mut out = String::with_capacity(body_md.len() * 2);
    let mut warnings = Vec::new();

    let mut list_stack: Vec<ListFrame> = Vec::new();
    let mut in_code: Option<(String, String)> = None;
    let mut in_image: Option<(ExportImage, bool)> = None;
    let mut in_quote_callout: Vec<Option<BlockQuoteKind>> = Vec::new();
    let mut table_buf: Option<TableBuf> = None;
    let mut table_number = 0usize;
    let mut footnotes = Footnotes::default();

    let scan = scan_headings_and_anchors(body_md, md_opts, shift_headings, title);
    let mut heading_idx = 0usize;

    let mut tags = InlineTags::default();
    let mut html_block = 0;
    let mut events = coalesce_html(Parser::new_ext(body_md, md_opts)).peekable();
    while let Some((event, start)) = events.next() {
        if let Some((lang, mut code)) = in_code.take() {
            match event {
                Event::Text(t) | Event::Code(t) => {
                    code.push_str(&t);
                    in_code = Some((lang, code));
                    continue;
                }
                Event::End(TagEnd::CodeBlock) => {
                    if lang.eq_ignore_ascii_case("mermaid") {
                        match mermaid.render(&code, body_start + start, |svg| {
                            write_asset(assets_out_dir, "mermaid", "svg", svg.as_bytes())
                        }) {
                            Ok(fname) => {
                                let diagram = format!("#image(\"{fname}\")");
                                let content = if number_figures {
                                    numbered_image(&diagram)
                                } else {
                                    diagram
                                };
                                out.push_str(&format!("#align(center)[{content}]\n\n"));
                                continue;
                            }
                            Err(warning) => warnings.push(warning),
                        }
                    }
                    let lang_arg = if lang.trim().is_empty() {
                        String::new()
                    } else {
                        format!("lang: \"{}\", ", escape_typst_string(lang.trim()))
                    };
                    out.push_str(&format!(
                        "#raw(block: true, {lang_arg}\"{}\")\n\n",
                        escape_typst_string(code.trim_end_matches('\n'))
                    ));
                    continue;
                }
                _ => {
                    in_code = Some((lang, code));
                    continue;
                }
            }
        }

        if let Some((image, started_at_block)) = &mut in_image {
            match event {
                Event::Text(t) | Event::Code(t) => {
                    image.alt.push_str(&t);
                }
                Event::End(TagEnd::Image) => {
                    image.finish_markdown_alt();
                    let in_cell = table_buf.as_ref().is_some_and(|t| t.in_cell);
                    let ends_at_para =
                        matches!(events.peek(), Some((Event::End(TagEnd::Paragraph), _)));
                    let standalone_block = *started_at_block && !in_cell && ends_at_para;
                    if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
                        tb.cur_cell_width += 12;
                    }
                    let snippet = render_image(
                        image,
                        source_dir,
                        assets_out_dir,
                        !standalone_block,
                        options,
                        &mut warnings,
                    );
                    push_cell_or_out(&mut table_buf, &mut out, &snippet);
                    in_image = None;
                }
                _ => {}
            }
            continue;
        }

        if let Event::End(end) = event
            && tags.end_of_run(end)
        {
            push_cell_or_out(&mut table_buf, &mut out, &tags.finish());
        }
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading_idx += 1;
                if heading_idx == 1 && scan.hide_title {
                    // Keep the original index and slug, but no visible heading,
                    // page break, counter increment or outline entry.
                    events.find(|(event, _)| matches!(event, Event::End(TagEnd::Heading(_))));
                    if scan.referenced_headings.contains(&heading_idx) {
                        out.push_str("#metadata(\"mt-title\") <mt-h-1>\n\n");
                    }
                    continue;
                }
                let adj = level as usize + 1 - scan.min_heading as usize;
                out.push_str(&"=".repeat(adj));
                out.push(' ');
            }
            Event::End(TagEnd::Heading(_)) => {
                if scan.referenced_headings.contains(&heading_idx) {
                    out.push_str(&format!(" <mt-h-{heading_idx}>\n\n"));
                } else {
                    out.push_str("\n\n");
                }
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => {
                if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
                    tb.cur_cell.push(' ');
                } else if !out.ends_with("\n\n") {
                    out.push_str("\n\n");
                }
            }
            Event::Start(Tag::BlockQuote(kind)) => {
                in_quote_callout.push(kind);
                if let Some(k) = kind {
                    let k_str = match k {
                        BlockQuoteKind::Note => "note",
                        BlockQuoteKind::Tip => "tip",
                        BlockQuoteKind::Important => "important",
                        BlockQuoteKind::Warning => "warning",
                        BlockQuoteKind::Caution => "caution",
                    };
                    out.push_str(&format!("#callout(kind: \"{k_str}\")[\n"));
                } else {
                    out.push_str("#quote(block: true)[\n");
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                in_quote_callout.pop();
                out.push_str("]\n\n");
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                in_code = Some((lang, String::new()));
            }
            Event::Start(Tag::List(start_num)) => {
                let indent = list_stack.last().map_or(0, |frame| frame.child_indent);
                list_stack.push(ListFrame {
                    next_number: start_num,
                    indent,
                    child_indent: indent,
                    task_item: false,
                });
            }
            Event::End(TagEnd::List(_)) => {
                list_stack.pop();
                if list_stack.is_empty() {
                    out.push('\n');
                }
            }
            Event::Start(Tag::Item) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                if let Some(frame) = list_stack.last_mut() {
                    // Loose lists wrap the task marker in a paragraph.
                    if matches!(events.peek(), Some((Event::Start(Tag::Paragraph), _))) {
                        events.next();
                    }
                    out.push_str(&" ".repeat(frame.indent));
                    if frame.next_number.is_none()
                        && let Some((Event::TaskListMarker(checked), _)) = events.peek()
                    {
                        // Put the checkbox in the actual list marker slot so
                        // wrapped lines and nested items align with the text.
                        frame.task_item = true;
                        frame.child_indent = frame.indent + 2;
                        out.push_str(&format!(
                            "#block(above: 0.6em, below: 0.6em)[#list(marker: [#mt-task({checked})], body-indent: 0.4em)["
                        ));
                        events.next();
                        continue;
                    }
                    // Typst aligns nested items with the text after the parent
                    // marker. Its width changes at 10., 100., and so on.
                    let marker = match &mut frame.next_number {
                        Some(n) => {
                            let marker = format!("{n}. ");
                            *n += 1;
                            marker
                        }
                        None => "- ".to_owned(),
                    };
                    frame.child_indent = frame.indent + marker.len();
                    out.push_str(&marker);
                }
            }
            Event::End(TagEnd::Item) => {
                if let Some(frame) = list_stack.last_mut()
                    && std::mem::take(&mut frame.task_item)
                {
                    out.push_str("]]");
                }
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::TaskListMarker(checked) => {
                out.push_str(if checked {
                    "#mt-task(true) "
                } else {
                    "#mt-task(false) "
                });
            }
            Event::Start(Tag::Table(aligns)) => {
                table_buf = Some(TableBuf {
                    aligns,
                    in_head: false,
                    headers: Vec::new(),
                    rows: Vec::new(),
                    cur_row: Vec::new(),
                    cur_cell: String::new(),
                    cur_cell_width: 0,
                    col_widths: Vec::new(),
                    in_cell: false,
                });
            }
            Event::Start(Tag::TableHead) => {
                if let Some(tb) = table_buf.as_mut() {
                    tb.in_head = true;
                    tb.cur_row.clear();
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(tb) = table_buf.as_mut() {
                    tb.headers = std::mem::take(&mut tb.cur_row);
                    tb.in_head = false;
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(tb) = table_buf.as_mut() {
                    tb.cur_row.clear();
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(tb) = table_buf.as_mut() {
                    let row = std::mem::take(&mut tb.cur_row);
                    tb.rows.push(row);
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some(tb) = table_buf.as_mut() {
                    tb.cur_cell.clear();
                    tb.cur_cell_width = 0;
                    tb.in_cell = true;
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(tb) = table_buf.as_mut() {
                    let col_idx = tb.cur_row.len();
                    if tb.col_widths.len() <= col_idx {
                        tb.col_widths.resize(col_idx + 1, 0);
                    }
                    tb.col_widths[col_idx] = tb.col_widths[col_idx].max(tb.cur_cell_width);
                    let cell = std::mem::take(&mut tb.cur_cell).trim().to_owned();
                    tb.cur_row.push(cell);
                    tb.in_cell = false;
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some(tb) = table_buf.take() {
                    let cols = tb
                        .headers
                        .len()
                        .max(tb.rows.iter().map(Vec::len).max().unwrap_or(0))
                        .max(1);
                    let col_specs = compute_table_columns(cols, &tb.col_widths);
                    let aligns: Vec<&str> = (0..cols)
                        .map(
                            |i| match tb.aligns.get(i).copied().unwrap_or(Alignment::None) {
                                Alignment::Left | Alignment::None => "left",
                                Alignment::Center => "center",
                                Alignment::Right => "right",
                            },
                        )
                        .collect();
                    if number_figures {
                        table_number += 1;
                        out.push_str("#mt-numbered-table(mt-table-head-style)[");
                    }
                    out.push_str(&format!(
                        "#table(\n  columns: ({}),\n  align: ({}),\n",
                        col_specs.join(", "),
                        aligns.join(", ")
                    ));
                    out.push_str("  table.header(");
                    if number_figures {
                        out.push_str(&format!("mt-table-caption({table_number}, {cols}), "));
                    }
                    for c in 0..cols {
                        let h = tb.headers.get(c).map(String::as_str).unwrap_or("");
                        out.push_str(&format!("[{h}], "));
                    }
                    out.push_str("),\n");
                    for row in &tb.rows {
                        for c in 0..cols {
                            let cell = row.get(c).map(String::as_str).unwrap_or("");
                            out.push_str(&format!("  [{cell}], "));
                        }
                        out.push('\n');
                    }
                    if number_figures {
                        out.push_str(&format!(") <mt-tbl-{table_number}>]\n\n"));
                    } else {
                        out.push_str(")\n\n");
                    }
                }
            }
            Event::Start(Tag::Strong) => push_cell_or_out(&mut table_buf, &mut out, "#strong["),
            Event::End(TagEnd::Strong) => push_cell_or_out(&mut table_buf, &mut out, "]"),
            Event::Start(Tag::Emphasis) => push_cell_or_out(&mut table_buf, &mut out, "#emph["),
            Event::End(TagEnd::Emphasis) => push_cell_or_out(&mut table_buf, &mut out, "]"),
            Event::Start(Tag::Strikethrough) => {
                push_cell_or_out(&mut table_buf, &mut out, "#strike[")
            }
            Event::End(TagEnd::Strikethrough) => push_cell_or_out(&mut table_buf, &mut out, "]"),
            Event::Start(Tag::Link {
                dest_url,
                link_type,
                ..
            }) => {
                let s = if link_type == pulldown_cmark::LinkType::Email {
                    format!("#link(\"mailto:{}\")[", escape_typst_string(&dest_url))
                } else if let Some(frag) = dest_url.trim().strip_prefix('#') {
                    let fragment = crate::export::percent_decode_path(frag);
                    let slug = crate::mv_core::markdown::github_heading_slug(&fragment);
                    if let Some(&idx) = scan.slug_to_idx.get(&slug) {
                        format!("#link(<mt-h-{idx}>)[")
                    } else if number_figures && let Some(reference) = object_reference(&fragment) {
                        reference
                    } else {
                        format!("#link(\"{}\")[", escape_typst_string(&dest_url))
                    }
                } else {
                    format!("#link(\"{}\")[", escape_typst_string(&dest_url))
                };
                push_cell_or_out(&mut table_buf, &mut out, &s);
            }
            Event::End(TagEnd::Link) => push_cell_or_out(&mut table_buf, &mut out, "]"),
            Event::Start(Tag::Image { dest_url, .. }) => {
                let in_cell = table_buf.as_ref().is_some_and(|t| t.in_cell);
                let at_block_start = !in_cell && (out.is_empty() || out.ends_with('\n'));
                in_image = Some((
                    ExportImage {
                        src: dest_url.to_string(),
                        ..Default::default()
                    },
                    at_block_start,
                ));
            }
            Event::Html(html) => {
                html_block += 1;
                let in_cell = table_buf.as_ref().is_some_and(|t| t.in_cell);
                let (snippet, partial) = Target::Typst(&scan.slug_to_idx).block(&html, |image| {
                    render_image(
                        image,
                        source_dir,
                        assets_out_dir,
                        in_cell,
                        options,
                        &mut warnings,
                    )
                });
                if partial {
                    warnings.push(format!("HTML block {html_block} contains unsupported media or excessive nesting. Check the exported content."));
                }
                push_cell_or_out(&mut table_buf, &mut out, &snippet);
            }
            Event::InlineHtml(html) => {
                if let Some(image) = ExportImage::from_html(&html) {
                    let in_cell = table_buf.as_ref().is_some_and(|t| t.in_cell);
                    let at_block_start = !in_cell && (out.is_empty() || out.ends_with('\n'));
                    let ends_at_para =
                        matches!(events.peek(), Some((Event::End(TagEnd::Paragraph), _)));
                    let inline = !(at_block_start && ends_at_para);
                    if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
                        tb.cur_cell_width += 12;
                    }
                    let snippet = render_image(
                        &image,
                        source_dir,
                        assets_out_dir,
                        inline,
                        options,
                        &mut warnings,
                    );
                    push_cell_or_out(&mut table_buf, &mut out, &snippet);
                } else if html.to_ascii_lowercase().contains("<img") {
                    warnings
                        .push("Skipped unsupported HTML image markup in Typst build".to_owned());
                } else {
                    let snippet = tags.render(&html, Target::Typst(&scan.slug_to_idx));
                    push_cell_or_out(&mut table_buf, &mut out, &snippet);
                }
            }
            Event::Start(Tag::FootnoteDefinition(label)) => footnotes.begin(&label, out.len()),
            Event::End(TagEnd::FootnoteDefinition) => footnotes.finish(&mut out),
            Event::FootnoteReference(label) => {
                let reference = if footnotes.definitions.is_empty() {
                    let (n, occurrence) = footnotes.reference(&label);
                    if occurrence == 1 {
                        format!("#footnote(mt-note-{n})<mt-note-{n}>")
                    } else {
                        format!("#footnote(<mt-note-{n}>)")
                    }
                } else {
                    // Nested notes can be cyclic. Preserve their Markdown text.
                    escape_typst_text(&format!("[^{label}]"))
                };
                push_cell_or_out(&mut table_buf, &mut out, &reference);
            }
            Event::Text(text) => {
                if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
                    tb.cur_cell_width += visual_text_width(&text);
                }
                let esc = escape_typst_text_with_highlights(&text);
                push_cell_or_out(&mut table_buf, &mut out, &esc);
            }
            Event::Code(code) => {
                if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
                    tb.cur_cell_width += visual_text_width(&code) + 2;
                }
                let s = format!("#raw(\"{}\")", escape_typst_string(&code));
                push_cell_or_out(&mut table_buf, &mut out, &s);
            }
            Event::InlineMath(latex) => {
                if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
                    tb.cur_cell_width += latex.trim().chars().count().clamp(4, 24);
                }
                let expr = latex_to_typst_math(&latex);
                let s = format!("${expr}$");
                push_cell_or_out(&mut table_buf, &mut out, &s);
            }
            Event::DisplayMath(latex) => {
                let expr = latex_to_typst_math(&latex);
                push_cell_or_out(&mut table_buf, &mut out, &format!("$ {expr} $\n\n"));
            }
            Event::SoftBreak => push_cell_or_out(&mut table_buf, &mut out, " "),
            Event::HardBreak => push_cell_or_out(&mut table_buf, &mut out, "\\\n"),
            Event::Rule => out.push_str("#line(length: 100%)\n\n"),
            _ => {}
        }
    }

    if !footnotes.notes.is_empty() {
        // Bind definitions first, even when they follow their references in Markdown.
        let mut definitions = String::new();
        for (i, note) in footnotes.notes.iter().enumerate() {
            if note.references == 0 {
                out.push_str(&escape_typst_text(&format!("\n\n[^{}]: ", note.label)));
                out.push_str(&note.body);
            } else {
                let n = i + 1;
                definitions.push_str(&format!("#let mt-note-{n} = [{}]\n", note.body.trim()));
            }
        }
        out.insert_str(0, &definitions);
    }
    CompiledTypst {
        body: out,
        warnings,
        omitted_title: scan.hide_title,
    }
}

fn push_cell_or_out(table_buf: &mut Option<TableBuf>, out: &mut String, s: &str) {
    if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
        tb.cur_cell.push_str(s);
    } else {
        out.push_str(s);
    }
}

fn numbered_image(img_expr: &str) -> String {
    format!("#figure([{img_expr}], caption: figure.caption(separator: [])[])")
}

fn render_image(
    image: &ExportImage,
    source_dir: Option<&Path>,
    assets_out_dir: &Path,
    inline: bool,
    options: CompilerOptions<'_>,
    warnings: &mut Vec<String>,
) -> String {
    let Some(name) = copy_image_for_typst(&image.src, source_dir, assets_out_dir) else {
        warnings.push(format!(
            "Skipped unresolvable image in Typst build: {}",
            image.src
        ));
        let label = if options.english { "Image" } else { "图片" };
        return escape_typst_text(&format!("[{label}: {}]", image.alt));
    };
    let mut img_args = vec![format!("\"{name}\"")];
    if let Some(width) = image.width {
        let points = width as f64 * 0.75;
        img_args.push(format!("width: calc.min({points}pt, size.width)"));
    }
    if !image.alt.is_empty() {
        img_args.push(format!("alt: \"{}\"", escape_typst_string(&image.alt)));
    }
    let img_expr = format!("#image({})", img_args.join(", "));
    if inline {
        // A linked image is inline even when it fills its own paragraph.
        // Measure inside the box so the enclosing column or table cell wins.
        if image.width.is_some() {
            return format!("#box[#layout(size => [{img_expr}])]");
        }
        return format!("#box[{img_expr}]");
    }
    let align = match image.align.as_deref() {
        Some("left") => "left",
        Some("right") => "right",
        _ => "center",
    };
    let trimmed_alt = image.alt.trim();
    let aligned = if !trimmed_alt.is_empty() || options.number_figures {
        let fig = if trimmed_alt.is_empty() {
            numbered_image(&img_expr)
        } else {
            format!(
                "#figure([{img_expr}], caption: [{}])",
                escape_typst_text(trimmed_alt)
            )
        };
        if align == "center" {
            format!("#align(center)[{fig}]")
        } else {
            format!("#[#show figure: set align({align}); #align({align})[{fig}]]")
        }
    } else {
        format!("#align({align})[{img_expr}]")
    };
    if image.width.is_some() {
        format!("#layout(size => [{aligned}])\n\n")
    } else {
        format!("{aligned}\n\n")
    }
}

pub(in crate::export) const MAX_TYPST_IMAGE_BYTES: u64 = 8 * 1024 * 1024;

fn copy_image_for_typst(
    raw_url: &str,
    source_dir: Option<&Path>,
    assets_out_dir: &Path,
) -> Option<String> {
    let candidate = crate::export::resolve_confined_local_image(raw_url, source_dir)?;
    let meta = fs::metadata(&candidate).ok()?;
    if !meta.is_file() || meta.len() > MAX_TYPST_IMAGE_BYTES {
        return None;
    }
    let ext = candidate
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg"
    ) {
        return None;
    }
    let bytes = fs::read(candidate).ok()?;
    write_asset(assets_out_dir, "asset", &ext, &bytes).ok()
}

/// Multiple exported .typ documents can share a directory. Only ever create
/// new files or reuse identical regular files. Never truncate a neighbor.
fn write_asset(dir: &Path, kind: &str, ext: &str, bytes: &[u8]) -> io::Result<String> {
    let digest = crate::storage::sha256_hex(bytes);
    let stem = format!("marktype-{kind}-{}", &digest[..32]);
    let mut name = format!("{stem}.{ext}");
    for suffix in 1..=64 {
        let path = dir.join(&name);
        match fs::File::create_new(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes) {
                    drop(file);
                    let _ = fs::remove_file(path);
                    return Err(err);
                }
                return Ok(name);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::symlink_metadata(&path)
                    .is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
                    && fs::read(&path).is_ok_and(|existing| existing == bytes)
                {
                    return Ok(name);
                }
                name = format!("{stem}-{suffix}.{ext}");
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_tables_share_spare_width_without_constraining_long_fields() {
        assert_eq!(
            compute_table_columns(4, &[8, 14, 20, 8]),
            ["14fr", "20fr", "26fr", "14fr"]
        );
        assert_eq!(compute_table_columns(4, &[14, 14, 14, 14]), ["1fr"; 4]);
        assert_eq!(compute_table_columns(2, &[8, 14]), ["auto"; 2]);
        assert_eq!(compute_table_columns(4, &[8, 14, 48, 8]), ["auto"; 4]);
    }

    #[test]
    fn wide_tables_and_code_wrap_without_altering_the_source() {
        use crate::export::typst::{
            default_metadata_for_doc,
            runner::{TypstAvailability, compile_typst_to_pdf, detect_typst},
            templates::{apply_template, list_templates},
        };

        let dir = tempfile::tempdir().unwrap();
        let token = "longIdentifierWithoutSpaces".repeat(8);
        let md = format!(
            "Path `{token}`\n\n| ID | Type | Default | Notes |\n|---|---|---|---|\n\
             | `{token}` | Boolean | 2026-12-15 | use when online |\n\n\
             ~~~rust\nlet value = \"{token}\";\n\nprintln!(\"{{value}}\");\n~~~"
        );
        let compiled = compile_markdown_to_typst(&md, None, dir.path(), false, None);
        assert!(compiled.body.contains("columns: (auto, auto, auto, auto)"));
        assert_eq!(compiled.body.matches(&token).count(), 3);
        let TypstAvailability::Found { path, .. } = detect_typst() else {
            return;
        };
        let mut meta = default_metadata_for_doc(&md, "Code");
        meta.paper = "a5".into();
        meta.show_cover = false;
        meta.show_toc = false;
        meta.layout.line_numbers = true;
        let typ = dir.path().join("wrap.typ");
        let pdf = dir.path().join("wrap.pdf");
        // Count actual rendered lines through their height. A clipped or
        // unbreakable long token compiled without warnings before this fix.
        let body = format!(
            r#"{}

#context {{
  let token = "{token}"
  assert(measure(raw(token), width: 120pt).height > 30pt)
  assert(measure(raw(token, block: true), width: 120pt).height > 50pt)
}}
"#,
            compiled.body
        );
        for template in list_templates(None) {
            fs::write(&typ, apply_template(&template, &meta, &body)).unwrap();
            compile_typst_to_pdf(&path, &typ, &pdf)
                .unwrap_or_else(|error| panic!("{}: {error}", template.id));
        }
    }

    #[test]
    fn markdown_image_sizes_scale_to_the_column_without_changing_captions() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("figure.svg"), "<svg/>").unwrap();
        let md = "![|640](figure.svg)\n\n![图注|640](figure.svg)\n\n![图注|640x480](figure.svg)";
        let result = compile_markdown_to_typst(md, Some(dir.path()), dir.path(), false, None);
        assert!(result.warnings.is_empty());
        let body = result.body;
        assert_eq!(
            body.matches("width: calc.min(480pt, size.width)").count(),
            3
        );
        assert_eq!(body.matches("alt: \"图注\"").count(), 2);
        assert_eq!(body.matches("caption: [图注]").count(), 2);
        assert_eq!(body.matches("#figure(").count(), 2);
        assert!(!body.contains("|640") && !body.contains("height:"));
    }

    #[test]
    fn image_width_is_not_part_of_the_cover_title_links_or_missing_image_label() {
        use crate::export::typst::frontmatter::infer_first_heading;

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("figure.svg"), "<svg/>").unwrap();
        let md = "# A ![**Map**|640x480](figure.svg)\n\n[Jump](#a-map)\n\n\
                  ![图注|640](https://example.org/a.svg)";
        assert_eq!(infer_first_heading(md).as_deref(), Some("A Map"));
        let result = compile_markdown_to_typst(md, Some(dir.path()), dir.path(), false, None);
        assert!(
            result
                .body
                .contains("width: calc.min(480pt, size.width), alt: \"Map\"")
        );
        assert!(result.body.contains("#link(<mt-h-1>)[Jump]"));
        assert!(result.body.contains("\\[Image: 图注\\]"));
        assert!(!result.body.contains("|640"));
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("https://example.org/a.svg"));
    }

    #[test]
    fn image_width_and_alignment_work_independently_and_missing_images_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("figure.svg"), "<svg/>").unwrap();
        let md = r#"<img src="figure.svg" width="120" />

<p align="right"><img src="figure.svg" alt="Diagram" /></p>

<img src="missing.svg" alt="Missing" />"#;
        let result = compile_markdown_to_typst(md, Some(dir.path()), dir.path(), false, None);
        assert!(result.body.contains("#align(left)"), "{}", result.body);
        assert!(
            result.body.contains("calc.min(90pt, size.width)"),
            "{}",
            result.body
        );
        assert!(result.body.contains("#align(right)"), "{}", result.body);
        assert!(
            result.body.contains("caption: [Diagram]"),
            "{}",
            result.body
        );
        assert!(
            result.body.contains("\\[Image: Missing\\]"),
            "{}",
            result.body
        );
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("missing.svg"));

        let zh = compile_markdown_to_typst_localized(
            "<img src=\"missing.svg\" alt=\"缺失\" />",
            Some(dir.path()),
            dir.path(),
            None,
            CompilerOptions {
                shift_headings: false,
                english: false,
                title: OpeningTitle::Keep,
                number_figures: false,
            },
        );
        assert!(zh.body.contains("\\[图片: 缺失\\]"), "{}", zh.body);
    }

    #[test]
    fn asset_creation_preserves_conflicting_contents_even_with_a_matching_filename() {
        let dir = tempfile::tempdir().unwrap();
        let write = || write_asset(dir.path(), "asset", "png", b"new").unwrap();
        let original_name = write();
        let existing = dir.path().join(&original_name);
        fs::write(&existing, b"old").unwrap();
        let alternate_name = write();
        assert_ne!(original_name, alternate_name);
        assert_eq!(alternate_name, write());
        assert_eq!(fs::read(existing).unwrap(), b"old");
        assert_eq!(fs::read(dir.path().join(alternate_name)).unwrap(), b"new");
    }
}
