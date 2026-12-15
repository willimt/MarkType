//! Markdown -> Typst AST compiler with strict escaping, math translation,
//! local asset copying, and Mermaid SVG embedding.

use super::frontmatter::strip_frontmatter;
use crate::export::raw_html::{InlineTags, Target, coalesce_html};
use crate::export::{ExportImage, Footnotes, MermaidHook};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd,
};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct CompiledTypst {
    pub body: String,
    pub warnings: Vec<String>,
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
}

struct TableBuf {
    aligns: Vec<Alignment>,
    in_head: bool,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    cur_row: Vec<String>,
    cur_cell: String,
    in_cell: bool,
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
        shift_headings,
        render_mermaid,
        true,
    )
}

pub(super) fn compile_markdown_to_typst_localized(
    markdown: &str,
    source_dir: Option<&Path>,
    assets_out_dir: &Path,
    shift_headings: bool,
    render_mermaid: Option<MermaidHook<'_>>,
    english: bool,
) -> CompiledTypst {
    let body_md = strip_frontmatter(markdown);
    let body_start = markdown.len() - body_md.len();
    let mut mermaid = crate::export::MermaidRenderer::new(markdown, render_mermaid, english);
    let md_opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM;

    let mut out = String::with_capacity(body_md.len() * 2);
    let mut warnings = Vec::new();

    let mut list_stack: Vec<ListFrame> = Vec::new();
    let mut in_code: Option<(String, String)> = None;
    let mut in_image: Option<ExportImage> = None;
    let mut in_quote_callout: Vec<Option<BlockQuoteKind>> = Vec::new();
    let mut table_buf: Option<TableBuf> = None;
    let mut footnotes = Footnotes::default();

    // Detect minimum heading level if shift_headings is enabled
    let min_heading = if shift_headings {
        Parser::new_ext(body_md, md_opts)
            .filter_map(|ev| match ev {
                Event::Start(Tag::Heading { level, .. }) => Some(level as u8),
                _ => None,
            })
            .min()
            .unwrap_or(1)
    } else {
        1
    };

    let mut tags = InlineTags::default();
    let mut html_block = 0;
    for (event, start) in coalesce_html(Parser::new_ext(body_md, md_opts)) {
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
                                out.push_str(&format!(
                                    "#align(center)[#image(\"{fname}\", width: 92%)]\n\n"
                                ));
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

        if let Some(image) = &mut in_image {
            match event {
                Event::Text(t) | Event::Code(t) => {
                    image.alt.push_str(&t);
                }
                Event::End(TagEnd::Image) => {
                    let snippet = render_image(image, source_dir, assets_out_dir, &mut warnings);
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
                let raw_lvl = level as usize;
                let adj = if shift_headings && min_heading == 1 {
                    raw_lvl
                } else if shift_headings {
                    (raw_lvl.saturating_sub(min_heading as usize - 1)).max(1)
                } else {
                    raw_lvl
                };
                out.push_str(&"=".repeat(adj.clamp(1, 6)));
                out.push(' ');
            }
            Event::End(TagEnd::Heading(_)) => out.push_str("\n\n"),
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => {
                if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
                    tb.cur_cell.push(' ');
                } else {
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
                    out.push_str(&" ".repeat(frame.indent));
                    out.push_str(&marker);
                }
            }
            Event::End(TagEnd::Item) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::TaskListMarker(checked) => {
                out.push_str(if checked { "☑ " } else { "☐ " });
            }
            Event::Start(Tag::Table(aligns)) => {
                table_buf = Some(TableBuf {
                    aligns,
                    in_head: false,
                    headers: Vec::new(),
                    rows: Vec::new(),
                    cur_row: Vec::new(),
                    cur_cell: String::new(),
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
                    tb.in_cell = true;
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(tb) = table_buf.as_mut() {
                    let cell = std::mem::take(&mut tb.cur_cell).trim().to_owned();
                    tb.cur_row.push(cell);
                    tb.in_cell = false;
                }
            }
            Event::End(TagEnd::Table) => {
                if let Some(tb) = table_buf.take() {
                    let cols = tb.headers.len().max(1);
                    let aligns: Vec<&str> = (0..cols)
                        .map(
                            |i| match tb.aligns.get(i).copied().unwrap_or(Alignment::None) {
                                Alignment::Left | Alignment::None => "left",
                                Alignment::Center => "center",
                                Alignment::Right => "right",
                            },
                        )
                        .collect();
                    out.push_str(&format!(
                        "#table(\n  columns: ({}),\n  align: ({}),\n  stroke: 0.5pt + luma(200),\n  inset: 7pt,\n",
                        vec!["auto"; cols].join(", "),
                        aligns.join(", ")
                    ));
                    out.push_str("  table.header(");
                    for c in 0..cols {
                        let h = tb.headers.get(c).map(String::as_str).unwrap_or("");
                        out.push_str(&format!("[#text(weight: \"bold\")[{h}]], "));
                    }
                    out.push_str("),\n");
                    for row in &tb.rows {
                        for c in 0..cols {
                            let cell = row.get(c).map(String::as_str).unwrap_or("");
                            out.push_str(&format!("  [{cell}], "));
                        }
                        out.push('\n');
                    }
                    out.push_str(")\n\n");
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
            Event::Start(Tag::Link { dest_url, .. }) => {
                let s = format!("#link(\"{}\")[", escape_typst_string(&dest_url));
                push_cell_or_out(&mut table_buf, &mut out, &s);
            }
            Event::End(TagEnd::Link) => push_cell_or_out(&mut table_buf, &mut out, "]"),
            Event::Start(Tag::Image { dest_url, .. }) => {
                in_image = Some(ExportImage {
                    src: dest_url.to_string(),
                    ..Default::default()
                });
            }
            Event::Html(html) => {
                html_block += 1;
                let (snippet, partial) = Target::Typst.block(&html, |image| {
                    render_image(image, source_dir, assets_out_dir, &mut warnings)
                });
                if partial {
                    warnings.push(format!("HTML block {html_block} contains unsupported media or excessive nesting. Check the exported content."));
                }
                push_cell_or_out(&mut table_buf, &mut out, &snippet);
            }
            Event::InlineHtml(html) => {
                if let Some(image) = ExportImage::from_html(&html) {
                    let snippet = render_image(&image, source_dir, assets_out_dir, &mut warnings);
                    push_cell_or_out(&mut table_buf, &mut out, &snippet);
                } else if html.to_ascii_lowercase().contains("<img") {
                    warnings
                        .push("Skipped unsupported HTML image markup in Typst build".to_owned());
                } else {
                    let snippet = tags.render(&html, Target::Typst);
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
                let esc = escape_typst_text_with_highlights(&text);
                push_cell_or_out(&mut table_buf, &mut out, &esc);
            }
            Event::Code(code) => {
                let s = format!("#raw(\"{}\")", escape_typst_string(&code));
                push_cell_or_out(&mut table_buf, &mut out, &s);
            }
            Event::InlineMath(latex) => {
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
            Event::Rule => out.push_str("#line(length: 100%, stroke: 0.6pt + luma(200))\n\n"),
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
    }
}

fn push_cell_or_out(table_buf: &mut Option<TableBuf>, out: &mut String, s: &str) {
    if let Some(tb) = table_buf.as_mut().filter(|t| t.in_cell) {
        tb.cur_cell.push_str(s);
    } else {
        out.push_str(s);
    }
}

fn render_image(
    image: &ExportImage,
    source_dir: Option<&Path>,
    assets_out_dir: &Path,
    warnings: &mut Vec<String>,
) -> String {
    let Some(name) = copy_image_for_typst(&image.src, source_dir, assets_out_dir) else {
        warnings.push(format!(
            "Skipped unresolvable image in Typst build: {}",
            image.src
        ));
        return escape_typst_text(&format!("[图片: {}]", image.alt));
    };
    let align = match image.align.as_deref() {
        Some("left") => "left",
        Some("right") => "right",
        _ => "center",
    };
    let alt = escape_typst_string(&image.alt);
    if let Some(width) = image.width {
        // Convert CSS pixels at 96 dpi to points and fit narrow page/table columns.
        let points = width as f64 * 0.75;
        format!(
            "#layout(size => [#align({align})[#image(\"{name}\", width: calc.min({points}pt, size.width), alt: \"{alt}\")]])\n\n"
        )
    } else {
        format!("#align({align})[#image(\"{name}\", width: 88%, alt: \"{alt}\")]\n\n")
    }
}

fn copy_image_for_typst(
    raw_url: &str,
    source_dir: Option<&Path>,
    assets_out_dir: &Path,
) -> Option<String> {
    const MAX_TYPST_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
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
    fn image_width_and_alignment_work_independently_and_missing_images_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("figure.svg"), "<svg/>").unwrap();
        let md = r#"<img src="figure.svg" width="120" />

<p align="right"><img src="figure.svg" /></p>

<img src="missing.svg" alt="Missing" />"#;
        let result = compile_markdown_to_typst(md, Some(dir.path()), dir.path(), false, None);
        assert!(result.body.contains("#align(left)"));
        assert!(result.body.contains("calc.min(90pt, size.width)"));
        assert!(result.body.contains("#align(right)"));
        assert!(result.body.contains("Missing"));
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("missing.svg"));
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
