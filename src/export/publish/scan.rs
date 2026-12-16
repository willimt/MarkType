//! Keep original Markdown byte ranges. Re-serializing a syntax tree loses
//! HTML attributes, shortcut references, front matter and users' whitespace.
use super::{MAX_MARKS, text};
use crate::export::{
    raw_html::{HtmlNode, parse_html_fragment},
    typst::{
        compiler::{append_heading_text, heading_slug, markdown_options},
        frontmatter::strip_frontmatter,
    },
};
use pulldown_cmark::{BrokenLink, Event, LinkType, Parser, Tag, TagEnd};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

pub(super) struct Reference {
    pub(super) image: bool,
    pub(super) url: String,
    pub(super) start: usize,
    pub(super) target: Option<Range<usize>>,
}

pub(super) struct Heading {
    pub(super) plain: String,
    pub(super) slug: String,
    pub(super) level: u8,
    pub(super) start: usize,
}

#[derive(Default)]
pub(super) struct Scan {
    pub(super) references: Vec<Reference>,
    pub(super) headings: Vec<Heading>,
    pub(super) formulas: Vec<(usize, String)>,
    pub(super) broken: Vec<usize>,
    pub(super) edits: Edits,
}

#[derive(Default)]
pub(super) struct Edits(BTreeMap<usize, (usize, String)>);
impl Edits {
    pub(super) fn set(&mut self, range: Range<usize>, value: String) {
        // Multiple uses of the same reference all share a destination.
        self.0.insert(range.start, (range.end, value));
    }

    pub(super) fn apply(self, source: &str, english: bool) -> Result<String, String> {
        let mut out = String::with_capacity(source.len());
        let mut end = 0;
        for (start, (next, value)) in self.0 {
            let part = source.get(end..start).ok_or_else(|| {
                text(
                    english,
                    "图片或链接的范围重叠，已取消导出。",
                    "Overlapping link or image ranges. Export cancelled.",
                )
            })?;
            out.push_str(part);
            out.push_str(&value);
            end = next;
        }
        out.push_str(&source[end..]);
        Ok(out)
    }
}

/// A single long reference definition may expand into thousands of uses.
/// Limit copied destinations independently of source length and token count.
pub(super) fn count_urls(bytes: &mut u64, additional: usize, english: bool) -> Result<(), String> {
    *bytes = bytes.saturating_add(additional as u64);
    if *bytes > crate::storage::MAX_DOC_BYTES {
        return Err(text(
            english,
            "展开后的图片与链接地址合计超过 32 MiB，请分批处理。",
            "Expanded image and link URLs exceed 32 MiB. Process fewer documents at once.",
        ));
    }
    Ok(())
}

/// Skip the complete label, including a linked image or escaped brackets.
fn after_label(raw: &str) -> Option<usize> {
    let mut depth = 0;
    let mut escaped = false;
    let mut ticks = 0;
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if escaped {
            escaped = false;
        } else if c == 96 {
            let run = bytes[i..].iter().take_while(|&&b| b == 96).count();
            if ticks == run {
                ticks = 0;
            } else if ticks == 0 {
                ticks = run;
            }
            i += run;
            continue;
        } else if ticks == 0 {
            match c {
                b'\\' => escaped = true,
                b'[' => depth += 1,
                b']' if depth == 1 => return Some(i + 1),
                b']' if depth > 1 => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn destination(raw: &str, base: usize, separator: char) -> Option<Range<usize>> {
    let start = after_label(raw)?;
    let rest = raw[start..].strip_prefix(separator)?.trim_start();
    let angle = rest.starts_with('<');
    let rest = rest.strip_prefix('<').unwrap_or(rest);
    let at = base + raw.len() - rest.len();
    let mut depth = 0;
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '>' if angle => return Some(at..at + i),
            _ if angle => {}
            '(' => depth += 1,
            ')' if depth == 0 => return Some(at..at + i),
            ')' => depth -= 1,
            _ if c.is_ascii_whitespace() => return Some(at..at + i),
            _ => {}
        }
    }
    (!angle && separator == ':').then_some(at..at + rest.len())
}

fn isolate_reference(
    edits: &mut Edits,
    raw: &str,
    at: usize,
    kind: LinkType,
    prefix: &str,
    id: &str,
) {
    let Some(end) = after_label(raw) else { return };
    match kind {
        LinkType::Reference => {
            if let Some(pos) = raw[end..].find('[') {
                let i = at + end + pos + 1;
                edits.set(i..i, prefix.to_owned());
            }
        }
        LinkType::Collapsed | LinkType::Shortcut => {
            edits.set(at + end..at + raw.len(), format!("[{prefix}{id}]"));
        }
        _ => {}
    }
}

pub(super) fn scan(source: &str, chapter: Option<usize>, english: bool) -> Result<Scan, String> {
    // Merge has already removed each chapter's metadata.
    let body = if chapter.is_some() {
        source
    } else {
        strip_frontmatter(source)
    };
    let base = source.len() - body.len();
    let mut out = Scan::default();
    let mut broken = Vec::new();
    let mut events = Parser::new_with_broken_link_callback(
        body,
        markdown_options(),
        Some(|link: BrokenLink<'_>| {
            // Bare [text] is often prose. Only flag explicit label references.
            if chapter.is_none()
                && broken.len() < MAX_MARKS
                && matches!(link.link_type, LinkType::Reference | LinkType::Collapsed)
            {
                broken.push(base + link.span.start);
            }
            None
        }),
    )
    .into_offset_iter();
    // Reference definitions and footnotes are document-scoped. Namespace them
    // before concatenation, including unused definitions and shortcut syntax.
    let prefix = chapter.map(|n| format!("mt{n}-"));
    if let Some(prefix) = prefix.as_ref() {
        for (_, def) in events.reference_definitions().iter() {
            let raw = &body[def.span.clone()];
            if let Some(open) = raw.find('[') {
                let i = base + def.span.start + open + 1;
                out.edits.set(i..i, prefix.clone());
            }
        }
    }
    let mut in_code = false;
    let mut heading = None;
    let mut plain = String::new();
    let mut image_start = None;
    let mut counts = HashMap::new();
    let mut html_skip = None;
    let mut in_html_block = false;
    let mut url_bytes = 0;
    while let Some((event, range)) = events.next() {
        if out.references.len() + out.headings.len() + out.formulas.len() + out.edits.0.len()
            > MAX_MARKS
        {
            return Err(too_many(english));
        }
        let at = range.start + base;
        let raw = &body[range];
        if heading.is_some() {
            append_heading_text(&mut plain, &mut image_start, &event);
        }
        match event {
            Event::Start(Tag::CodeBlock(_)) => in_code = true,
            Event::End(TagEnd::CodeBlock) => in_code = false,
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some((level as u8, at));
                plain.clear();
                image_start = None;
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, start)) = heading.take() {
                    let slug = heading_slug(&plain, out.headings.len() + 1, &mut counts);
                    out.headings.push(Heading {
                        plain: std::mem::take(&mut plain),
                        slug,
                        level,
                        start,
                    });
                }
            }
            Event::Start(
                Tag::Image {
                    link_type,
                    ref dest_url,
                    ref id,
                    ..
                }
                | Tag::Link {
                    link_type,
                    ref dest_url,
                    ref id,
                    ..
                },
            ) => {
                let image = matches!(event, Event::Start(Tag::Image { .. }));
                if link_type == LinkType::Email {
                    continue;
                }
                count_urls(&mut url_bytes, dest_url.len(), english)?;
                let target = match link_type {
                    LinkType::Inline => destination(raw, at, '('),
                    LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut => {
                        if let Some(prefix) = &prefix {
                            isolate_reference(&mut out.edits, raw, at, link_type, prefix, id);
                        }
                        events.reference_definitions().get(id).and_then(|def| {
                            destination(&body[def.span.clone()], base + def.span.start, ':')
                        })
                    }
                    _ => None,
                };
                out.references.push(Reference {
                    image,
                    url: dest_url.to_string(),
                    start: at,
                    target,
                });
            }
            Event::Start(Tag::FootnoteDefinition(_)) | Event::FootnoteReference(_) => {
                if let Some(prefix) = &prefix
                    && let Some(pos) = raw.find("[^")
                {
                    let i = at + pos + 2;
                    out.edits.set(i..i, prefix.clone());
                }
            }
            Event::Start(Tag::HtmlBlock) => {
                // Pulldown can split block contents at line endings. Scan
                // the complete block once so multi-line attributes stay intact.
                in_html_block = true;
                scan_html(raw, at, &mut html_skip, &mut out.references, english)?;
            }
            Event::End(TagEnd::HtmlBlock) => in_html_block = false,
            Event::Html(_) | Event::InlineHtml(_) if !in_html_block => {
                scan_html(raw, at, &mut html_skip, &mut out.references, english)?;
            }
            Event::InlineMath(expr) | Event::DisplayMath(expr) if chapter.is_none() => {
                out.formulas.push((at, expr.to_string()));
            }
            Event::Text(_) if chapter.is_none() && !in_code && raw.contains('$') => {
                // An unmatched display delimiter is emitted as ordinary text,
                // occasionally as two separate dollar-sign events. Do not
                // flag currency, escaped dollars or inline code.
                for (i, _) in raw.match_indices('$') {
                    let pos = at + i;
                    if let Some(tail) = source[pos..].strip_prefix("$$")
                        && matches!(
                            source[..pos]
                                .trim_end_matches([' ', '\t'])
                                .as_bytes()
                                .last(),
                            None | Some(b'\n')
                        )
                        && matches!(
                            tail.trim_start_matches([' ', '\t', '\r'])
                                .as_bytes()
                                .first(),
                            None | Some(b'\n')
                        )
                    {
                        out.formulas.push((pos, String::new()));
                    }
                }
            }
            _ => {}
        }
    }
    drop(events);
    out.broken = broken;
    Ok(out)
}

pub(super) fn too_many(english: bool) -> String {
    text(
        english,
        "文稿中的标题、图片、公式或链接过多，请分批处理。",
        "Too many headings, images, formulas or links. Please process fewer at once.",
    )
}

/// Only inspect markup already classified as HTML by the Markdown parser.
/// Keep exact source offsets and skip comments and inert HTML containers.
fn scan_html(
    raw: &str,
    base: usize,
    skip: &mut Option<String>,
    refs: &mut Vec<Reference>,
    english: bool,
) -> Result<(), String> {
    let mut tail = raw;
    while !tail.is_empty() {
        if let Some(end) = skip {
            let Some(pos) = tail
                .as_bytes()
                .windows(end.len())
                .position(|part| part.eq_ignore_ascii_case(end.as_bytes()))
            else {
                break;
            };
            tail = &tail[pos + end.len()..];
            *skip = None;
            continue;
        }
        let Some(open) = tail.find('<') else { break };
        let tag = &tail[open..];
        if let Some(after) = tag.strip_prefix("<!--") {
            *skip = Some("-->".to_owned());
            tail = after;
            continue;
        }
        let name = tag[1..]
            .split([' ', '\t', '\r', '\n', '>', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut quoted = None;
        let Some(end) = tag[1..].find(|c: char| {
            if quoted == Some(c) {
                quoted = None;
            } else if quoted.is_none() && matches!(c, '\'' | '"') {
                quoted = Some(c);
            } else if quoted.is_none() && c == '>' {
                return true;
            }
            false
        }) else {
            break;
        };
        let element = &tag[..end + 2];
        tail = &tag[end + 2..];
        let attr = match name.as_str() {
            "script" | "style" | "template" | "noscript" | "textarea" | "pre" | "code" => {
                *skip = Some(format!("</{name}>"));
                continue;
            }
            "img" => "src",
            "a" => "href",
            _ => continue,
        };
        let Some(span) = attr_span(element, attr) else {
            continue;
        };
        let url = &element[span.clone()];
        let url = if url.contains('&') {
            parse_html_fragment(element)
                .iter()
                .find_map(|node| match node {
                    HtmlNode::Element(el) => el.attr(attr).map(str::to_string),
                    _ => None,
                })
                .unwrap_or_else(|| url.to_owned())
        } else {
            url.to_owned()
        };
        if refs.len() >= MAX_MARKS {
            return Err(too_many(english));
        }
        let start = base + raw.len() - tag.len();
        refs.push(Reference {
            image: name == "img",
            url,
            start,
            target: Some(start + span.start..start + span.end),
        });
    }
    Ok(())
}

fn attr_span(tag: &str, wanted: &str) -> Option<Range<usize>> {
    let mut rest = tag[..tag.len() - 1].trim_start_matches(|c: char| !c.is_ascii_whitespace());
    loop {
        rest = rest.trim_start();
        let len = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .unwrap_or(rest.len());
        if len == 0 {
            return None;
        }
        let name = &rest[..len];
        rest = rest[len..].trim_start();
        let Some(after) = rest.strip_prefix('=') else {
            continue;
        };
        rest = after.trim_start();
        let quoted = rest.starts_with(['\'', '"']);
        let len = if quoted {
            let quote = rest.as_bytes()[0] as char;
            rest = &rest[1..];
            rest.find(quote)?
        } else {
            rest.find(char::is_whitespace).unwrap_or(rest.len())
        };
        if name.eq_ignore_ascii_case(wanted) {
            let start = tag.len() - 1 - rest.len();
            return Some(start..start + len);
        }
        rest = &rest[len + usize::from(quoted)..];
    }
}
