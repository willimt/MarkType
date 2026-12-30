//! HTML fragment parsing shared by the native preview and publishing formats.
//! Never pass through untrusted markup. The exporters build their own markup.

use super::{ExportImage, html, typst::compiler};
use html5ever::{ParseOpts, parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

const MAX_DOM_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HtmlNode {
    Text(String),
    Element(HtmlEl),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HtmlEl {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<HtmlNode>,
}

impl HtmlEl {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HtmlAlign {
    Left,
    Center,
    Right,
}

/// Parse an HTML snippet into a clean, depth-bounded DOM tree (stripping
/// `<script>`, `<style>`, `<noscript>`, `<template>` and comments).
pub(crate) fn parse_html_fragment(html: &str) -> Vec<HtmlNode> {
    parse_fragment(html, &mut false)
}

fn parse_fragment(html: &str, truncated: &mut bool) -> Vec<HtmlNode> {
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(html);
    let root = dom.document.clone();
    let body = find_child_tag(&root, "html")
        .and_then(|h| find_child_tag(&h, "body"))
        .unwrap_or(root);
    convert_children(&body, 0, truncated)
}

fn find_child_tag(handle: &Handle, tag: &str) -> Option<Handle> {
    for child in handle.children.borrow().iter() {
        if let NodeData::Element { name, .. } = &child.data
            && name.local.as_ref().eq_ignore_ascii_case(tag)
        {
            return Some(child.clone());
        }
    }
    None
}

fn convert_children(handle: &Handle, depth: usize, truncated: &mut bool) -> Vec<HtmlNode> {
    if depth >= MAX_DOM_DEPTH {
        *truncated |= !handle.children.borrow().is_empty();
        return Vec::new();
    }
    let mut out = Vec::new();
    for child in handle.children.borrow().iter() {
        match &child.data {
            NodeData::Text { contents } => {
                let s = contents.borrow().to_string();
                if !s.is_empty() {
                    out.push(HtmlNode::Text(s));
                }
            }
            NodeData::Element { name, attrs, .. } => {
                let tag = name.local.as_ref().to_ascii_lowercase();
                if matches!(
                    tag.as_str(),
                    "script" | "style" | "noscript" | "template" | "head" | "meta" | "link"
                ) {
                    continue;
                }
                let attr_list = attrs
                    .borrow()
                    .iter()
                    .map(|a| {
                        (
                            a.name.local.as_ref().to_ascii_lowercase(),
                            a.value.to_string(),
                        )
                    })
                    .collect();
                let children = convert_children(child, depth + 1, truncated);
                out.push(HtmlNode::Element(HtmlEl {
                    tag,
                    attrs: attr_list,
                    children,
                }));
            }
            _ => {}
        }
    }
    out
}

pub(crate) fn parse_align(el: &HtmlEl) -> Option<HtmlAlign> {
    if el.tag == "center" {
        return Some(HtmlAlign::Center);
    }
    if let Some(a) = el.attr("align") {
        match a.trim().to_ascii_lowercase().as_str() {
            "center" => return Some(HtmlAlign::Center),
            "right" => return Some(HtmlAlign::Right),
            "left" => return Some(HtmlAlign::Left),
            _ => {}
        }
    }
    if let Some(style) = el.attr("style") {
        for decl in style.split(';') {
            let mut parts = decl.splitn(2, ':');
            let prop = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            let val = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            if prop == "text-align" {
                match val.as_str() {
                    "center" => return Some(HtmlAlign::Center),
                    "right" | "end" => return Some(HtmlAlign::Right),
                    "left" | "start" => return Some(HtmlAlign::Left),
                    _ => {}
                }
            }
        }
    }
    None
}

pub(crate) fn parse_width_px(el: &HtmlEl) -> Option<u64> {
    if let Some(w) = el.attr("width") {
        let cleaned = w.trim().trim_end_matches("px").trim();
        if let Ok(n) = cleaned.parse::<u64>()
            && (16..=4096).contains(&n)
        {
            return Some(n);
        }
    }
    if let Some(style) = el.attr("style") {
        for decl in style.split(';') {
            let mut parts = decl.splitn(2, ':');
            let prop = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            let val = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            if (prop == "width" || prop == "max-width")
                && let Some(px_str) = val.strip_suffix("px")
                && let Ok(n) = px_str.trim().parse::<u64>()
                && (16..=4096).contains(&n)
            {
                return Some(n);
            }
        }
    }
    None
}

pub(crate) fn parse_css_color(raw: &str) -> Option<u32> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            return u32::from_str_radix(hex, 16).ok();
        }
        if hex.len() == 3 {
            let bytes = hex.as_bytes();
            let expanded = format!(
                "{0}{0}{1}{1}{2}{2}",
                bytes[0] as char, bytes[1] as char, bytes[2] as char
            );
            return u32::from_str_radix(&expanded, 16).ok();
        }
    }
    match s.as_str() {
        "red" | "crimson" => Some(0xdc2626),
        "orange" | "darkorange" => Some(0xd97706),
        "gold" | "yellow" => Some(0xca8a04),
        "green" | "forestgreen" | "seagreen" => Some(0x16a34a),
        "teal" | "cyan" => Some(0x0d9488),
        "blue" | "royalblue" | "dodgerblue" => Some(0x2563eb),
        "indigo" => Some(0x4f46e5),
        "purple" | "violet" | "magenta" => Some(0x9333ea),
        "pink" | "hotpink" => Some(0xdb2777),
        "gray" | "grey" | "dimgray" => Some(0x6b7280),
        "brown" | "saddlebrown" => Some(0x92400e),
        _ => None,
    }
}

pub(crate) fn parse_element_color(el: &HtmlEl) -> Option<u32> {
    if let Some(c) = el.attr("color")
        && let Some(rgb) = parse_css_color(c)
    {
        return Some(rgb);
    }
    if let Some(style) = el.attr("style") {
        for decl in style.split(';') {
            let mut parts = decl.splitn(2, ':');
            let prop = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            let val = parts.next().unwrap_or("").trim();
            if prop == "color"
                && let Some(rgb) = parse_css_color(val)
            {
                return Some(rgb);
            }
        }
    }
    None
}

/// Pulldown emits separate HTML tokens for individual lines. Parse a complete
/// block at a time so that children, multiline tags and comments stay together.
/// Preserve the starting byte for diagnostics on the original Markdown.
pub(crate) fn coalesce_html(parser: Parser<'_>) -> impl Iterator<Item = (Event<'_>, usize)> {
    let mut parser = parser.into_offset_iter();
    std::iter::from_fn(move || {
        let (event, range) = parser.next()?;
        if !matches!(event, Event::Start(Tag::HtmlBlock)) {
            return Some((event, range.start));
        }
        let mut block = String::new();
        for (event, _) in parser.by_ref() {
            match event {
                Event::Html(line) | Event::Text(line) => block.push_str(&line),
                Event::End(TagEnd::HtmlBlock) => break,
                _ => {}
            }
        }
        Some((Event::Html(block.into()), range.start))
    })
}

#[derive(Clone, Copy)]
pub(super) enum Target<'a> {
    Html(&'a html::RelativeLinks),
    Typst(&'a std::collections::HashMap<String, usize>),
}

impl Target<'_> {
    pub(super) fn href(self, raw: &str) -> String {
        let href = html::sanitize_href(raw);
        if let Self::Html(links) = self
            && !href.starts_with(['#', '?', '/', '\\'])
            && !href
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default()
                .contains(':')
        {
            return links.rebase(href);
        }
        href
    }

    fn text(self, value: &str) -> String {
        match self {
            Self::Html(_) => html::escape_html(value),
            Self::Typst(_) => compiler::escape_typst_text(value),
        }
    }

    fn span(self, el: &HtmlEl) -> (String, String) {
        let color = parse_element_color(el);
        let bg = el.attr("style").and_then(|style| {
            style.split(';').find_map(|rule| {
                let (name, value) = rule.split_once(':')?;
                if name.trim().eq_ignore_ascii_case("background-color") {
                    parse_css_color(value)
                } else {
                    None
                }
            })
        });
        match self {
            Self::Html(_) => {
                let mut styles = Vec::new();
                if let Some(color) = color {
                    styles.push(format!("color:#{color:06x}"));
                }
                if let Some(bg) = bg {
                    styles.push(format!("background-color:#{bg:06x}"));
                }
                if styles.is_empty() {
                    return ("<span>".into(), "</span>".into());
                }
                (
                    format!("<span style=\"{}\">", styles.join(";")),
                    "</span>".into(),
                )
            }
            Self::Typst(_) => {
                let mut open = String::new();
                let mut close = String::new();
                if let Some(color) = color {
                    open.push_str(&format!("#text(fill: rgb(\"#{color:06x}\"))["));
                    close.push(']');
                }
                if let Some(bg) = bg {
                    open.push_str(&format!("#highlight(fill: rgb(\"#{bg:06x}\"))["));
                    close.push(']');
                }
                (open, close)
            }
        }
    }

    // Build markup from a fixed vocabulary. Never interpolate arbitrary tag
    // names, CSS declarations, or event attributes from a Markdown file.
    fn inline(self, el: &HtmlEl) -> Option<(String, String)> {
        let (tag, func) = match el.tag.as_str() {
            "b" | "strong" => ("strong", "strong"),
            "i" | "em" => ("em", "emph"),
            "s" | "del" | "strike" => ("del", "strike"),
            "u" | "ins" => ("u", "underline"),
            "mark" => ("mark", "highlight"),
            "sub" => ("sub", "sub"),
            "sup" => ("sup", "super"),
            "code" => ("code", "strong"),
            "kbd" => ("kbd", "strong"),
            "span" | "font" => return Some(self.span(el)),
            "a" => {
                let href = self.href(el.attr("href").unwrap_or_default());
                return Some(match self {
                    Self::Html(_) => (
                        html::link_tag(&href, el.attr("title").unwrap_or_default()),
                        "</a>".into(),
                    ),
                    Self::Typst(anchors) => {
                        let open = if let Some(slug) = href.strip_prefix('#')
                            && let Some(&idx) = anchors.get(slug)
                        {
                            format!("#link(<mt-h-{idx}>)[")
                        } else {
                            format!("#link(\"{}\")[", compiler::escape_typst_string(&href))
                        };
                        (open, "]".into())
                    }
                });
            }
            _ => return None,
        };
        Some(match self {
            Self::Html(_) => (format!("<{tag}>"), format!("</{tag}>")),
            Self::Typst(_) => (format!("#{func}["), "]".into()),
        })
    }

    fn br(self) -> &'static str {
        match self {
            Self::Html(_) => "<br />\n",
            Self::Typst(_) => "\\\n",
        }
    }

    /// The boolean flags HTML blocks with unsupported media or omitted nested
    /// content. A successfully written file must not conceal these omissions.
    pub(super) fn block(
        self,
        raw: &str,
        mut image: impl FnMut(&ExportImage) -> String,
    ) -> (String, bool) {
        let mut out = String::new();
        let mut partial = false;
        let nodes = parse_fragment(raw, &mut partial);
        self.nodes(&nodes, None, &mut image, &mut out, &mut partial);
        if !out.trim().is_empty() {
            out.push_str("\n\n");
        }
        (out, partial)
    }

    fn nodes(
        self,
        nodes: &[HtmlNode],
        inherited: Option<HtmlAlign>,
        image: &mut impl FnMut(&ExportImage) -> String,
        out: &mut String,
        partial: &mut bool,
    ) {
        for node in nodes {
            let el = match node {
                HtmlNode::Text(text) => {
                    out.push_str(&self.text(text));
                    continue;
                }
                HtmlNode::Element(el) => el,
            };
            let align = parse_align(el).or(inherited);
            match el.tag.as_str() {
                "img" => {
                    let img = ExportImage {
                        src: el.attr("src").unwrap_or_default().to_owned(),
                        alt: el.attr("alt").unwrap_or_default().to_owned(),
                        title: el.attr("title").map(str::to_owned),
                        width: parse_width_px(el),
                        align: Some(
                            match align.unwrap_or(HtmlAlign::Left) {
                                HtmlAlign::Center => "center",
                                HtmlAlign::Right => "right",
                                HtmlAlign::Left => "left",
                            }
                            .into(),
                        ),
                    };
                    out.push_str(&image(&img));
                    continue;
                }
                "br" => {
                    out.push_str(self.br());
                    continue;
                }
                "video" | "audio" | "iframe" | "embed" | "object" | "canvas" | "svg" => {
                    *partial = true;
                    out.push_str(&self.text(&format!("[{}]", el.tag)));
                }
                "input"
                    if el
                        .attr("type")
                        .is_some_and(|ty| ty.eq_ignore_ascii_case("checkbox")) =>
                {
                    let checked = el.attr("checked").is_some();
                    out.push_str(match self {
                        Self::Html(_) => {
                            if checked {
                                "☑ "
                            } else {
                                "☐ "
                            }
                        }
                        Self::Typst(_) => {
                            if checked {
                                "#mt-task(true) "
                            } else {
                                "#mt-task(false) "
                            }
                        }
                    });
                    continue;
                }
                "hr" => {
                    out.push_str(if matches!(self, Self::Html(_)) {
                        "<hr />"
                    } else {
                        "\n\n#line(length: 100%)\n\n"
                    });
                    continue;
                }
                _ => {}
            }
            if let Some((open, close)) = self.inline(el) {
                out.push_str(&open);
                self.nodes(&el.children, align, image, out, partial);
                out.push_str(&close);
                continue;
            }
            let tag = el.tag.as_str();
            let supported = matches!(
                tag,
                "div"
                    | "p"
                    | "pre"
                    | "blockquote"
                    | "ul"
                    | "ol"
                    | "li"
                    | "table"
                    | "thead"
                    | "tbody"
                    | "tfoot"
                    | "th"
                    | "tr"
                    | "td"
                    | "caption"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "figure"
                    | "figcaption"
                    | "section"
                    | "article"
                    | "details"
                    | "summary"
                    | "dl"
                    | "dt"
                    | "dd"
            );
            if matches!(self, Self::Html(_)) && supported {
                if tag == "table" {
                    out.push_str("<div class=\"table-wrap\">");
                }
                out.push('<');
                out.push_str(tag);
                match tag {
                    "details" if el.attr("open").is_some() => out.push_str(" open"),
                    "ol" => {
                        if let Some(start) =
                            el.attr("start").and_then(|s| s.trim().parse::<i32>().ok())
                        {
                            out.push_str(&format!(" start=\"{start}\""));
                        }
                    }
                    "th" | "td" => {
                        for attr in ["colspan", "rowspan"] {
                            if let Some(span) =
                                el.attr(attr).and_then(|s| s.trim().parse::<u16>().ok())
                                && (2..=1000).contains(&span)
                            {
                                out.push_str(&format!(" {attr}=\"{span}\""));
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(alignment) = parse_align(el) {
                    let value = match alignment {
                        HtmlAlign::Left => "left",
                        HtmlAlign::Center => "center",
                        HtmlAlign::Right => "right",
                    };
                    out.push_str(&format!(" style=\"text-align:{value}\""));
                }
                out.push('>');
                self.nodes(&el.children, align, image, out, partial);
                out.push_str(&format!("</{tag}>"));
                if tag == "table" {
                    out.push_str("</div>");
                }
            } else {
                // Unknown wrappers degrade to visible content. Preserve cell
                // boundaries even for tables that cannot be laid out natively.
                self.nodes(&el.children, align, image, out, partial);
                if matches!(tag, "td" | "th") {
                    out.push(' ');
                } else if supported {
                    out.push_str("\n\n");
                }
            }
        }
    }
}

/// A blank line separates the summary from its Markdown body in a README.
/// The HTML parser closes the first fragment immediately. Keep that safe
/// default until a matching closing block appears in the same container.
#[derive(Default)]
pub(super) struct Disclosures {
    depth: usize,
    auto_closed: Vec<(usize, usize)>,
}

impl Disclosures {
    pub(super) fn observe(&mut self, event: &Event<'_>) {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::Item | Tag::FootnoteDefinition(_)) => {
                self.depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item | TagEnd::FootnoteDefinition) => {
                // A footnote, in particular, will leave the main output buffer.
                while self
                    .auto_closed
                    .last()
                    .is_some_and(|&(level, _)| level == self.depth)
                {
                    self.auto_closed.pop();
                }
                self.depth -= 1;
            }
            _ => {}
        }
    }

    pub(super) fn append(&mut self, raw: &str, safe: &str, body: &mut String) {
        const CLOSE: &str = "</details>";
        if raw.trim().eq_ignore_ascii_case(CLOSE)
            && let Some(&(level, pos)) = self.auto_closed.last()
            && level == self.depth
        {
            self.auto_closed.pop();
            body.replace_range(pos..pos + CLOSE.len(), "");
            body.push_str("</details>\n");
            return;
        }
        if self.auto_closed.len() < MAX_DOM_DEPTH
            && safe.trim_start().starts_with("<details")
            && let Some(content) = safe.trim_end().strip_suffix(CLOSE)
            && !raw.to_ascii_lowercase().contains("</details")
        {
            self.auto_closed
                .push((self.depth, body.len() + content.len()));
        }
        body.push_str(safe);
    }
}

/// Track supported inline tags separately from Markdown. Only emit closing
/// delimiters for tags we actually opened, including nested color spans.
#[derive(Default)]
pub(super) struct InlineTags(Vec<(String, String)>);

impl InlineTags {
    pub(super) fn end_of_run(&self, end: TagEnd) -> bool {
        !self.0.is_empty()
            && matches!(
                end,
                TagEnd::Paragraph
                    | TagEnd::Heading(_)
                    | TagEnd::TableCell
                    | TagEnd::Item
                    | TagEnd::FootnoteDefinition
            )
    }

    pub(super) fn render(&mut self, raw: &str, target: Target<'_>) -> String {
        let tag = raw.trim();
        if let Some(close) = tag.strip_prefix("</").and_then(|s| s.strip_suffix('>')) {
            if self
                .0
                .last()
                .is_some_and(|(name, _)| name.eq_ignore_ascii_case(close.trim()))
            {
                return self.0.pop().unwrap().1;
            }
        } else if let Some(HtmlNode::Element(el)) = parse_html_fragment(tag).first() {
            if el.tag == "br" {
                return target.br().to_owned();
            }
            if let Some((open, close)) = target.inline(el) {
                self.0.push((el.tag.clone(), close));
                return open;
            }
        }
        if matches!(target, Target::Html(_)) {
            html::escape_html(raw)
        } else {
            String::new()
        }
    }

    pub(super) fn finish(&mut self) -> String {
        self.0.drain(..).rev().map(|(_, close)| close).collect()
    }
}
