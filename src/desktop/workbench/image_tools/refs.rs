//! Find editable image destinations without serializing unrelated Markdown.

use super::super::markdown_spans::{label_end, unescaped};
use crate::export::raw_html::{HtmlNode, parse_html_fragment};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use std::ops::Range;
use std::path::{Component, Path};

// Repeated references can expand a single definition into many image URLs.
// Refuse an oversized list as a whole, rather than silently editing a prefix.
const MAX_PICTURES: usize = 16_384;

pub(super) fn local_image(url: &str) -> bool {
    let decoded = crate::export::decode_image_path(url);
    let path = Path::new(&decoded);
    !decoded.contains([':', '\0'])
        && !decoded.starts_with(['/', '\\'])
        && !path.components().any(|p| matches!(p, Component::ParentDir))
        && crate::desktop::media::is_image_path(path)
}

/// List rows and confirmations should not expose tokens from signed links.
/// Copying a link still returns the original, unchanged destination.
pub(super) fn display_url(url: &str) -> String {
    if url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        return "data:…".into();
    }
    let visible = url.split(['?', '#']).next().unwrap_or_default();
    if visible.contains("://") && visible.contains('@') {
        let Ok(mut parsed) = url::Url::parse(visible) else {
            return "…".into();
        };
        if parsed.set_username("").is_err() || parsed.set_password(None).is_err() {
            return "…".into();
        }
        return parsed.to_string();
    }
    visible.to_owned()
}

#[derive(Clone, Debug)]
pub(super) struct Picture {
    pub url: String,
    pub caption: String,
    span: Range<usize>,
    syntax: Syntax,
}

#[derive(Clone, Debug)]
enum Syntax {
    Destination,
    Reference(String),
    Html,
}

impl Picture {
    pub fn local(&self) -> bool {
        local_image(&self.url)
    }

    pub fn remote(&self) -> bool {
        crate::desktop::media::is_allowed_remote_url(&self.url)
    }

    fn replacement(&self, url: &str) -> String {
        let escaped = url
            .replace('&', "&amp;")
            .replace('<', "%3C")
            .replace('>', "%3E");
        match &self.syntax {
            Syntax::Destination => {
                if escaped.contains([' ', '(', ')']) {
                    format!("<{escaped}>")
                } else {
                    escaped
                }
            }
            // Inline this use only. Other images and ordinary links may share
            // the definition, which must not change for an unselected row.
            Syntax::Reference(title) => {
                if title.is_empty() {
                    format!("(<{escaped}>)")
                } else {
                    let title = title
                        .replace('&', "&amp;")
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"");
                    format!("(<{escaped}> \"{title}\")")
                }
            }
            Syntax::Html => format!("\"{}\"", escaped.replace('"', "&quot;")),
        }
    }
}

fn markdown_picture(
    source: &str,
    range: Range<usize>,
    end: usize,
    kind: LinkType,
    url: &str,
    title: &str,
) -> Option<Picture> {
    let alt = source.get(range.start..end)?.strip_prefix("![")?;
    let caption = crate::image_size::split_alt_size(alt).0.to_owned();
    let tail = source.get(end + 1..range.end)?;
    let (span, syntax) = if kind == LinkType::Inline {
        let inside = tail
            .strip_prefix('(')?
            .strip_suffix(')')?
            .trim_ascii_start();
        let start = range.end - 1 - inside.len();
        let len = if inside.starts_with('<') {
            unescaped(inside, '>')? + 1
        } else {
            inside
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(inside.len())
        };
        (start..start + len, Syntax::Destination)
    } else {
        // pulldown-cmark can leave the empty reference label outside the
        // event span for ![caption][]. Consume exactly those two brackets.
        let stop = match kind {
            LinkType::Collapsed if source.get(end + 1..)?.starts_with("[]") => end + 3,
            LinkType::Shortcut if tail.is_empty() => range.end,
            LinkType::Reference if tail.starts_with('[') && tail.ends_with(']') => range.end,
            _ => return None,
        };
        (end + 1..stop, Syntax::Reference(title.to_owned()))
    };
    Some(Picture {
        url: url.to_owned(),
        caption,
        span,
        syntax,
    })
}

// Skip quoted text in other attributes, comments and raw text elements. The
// HTML parser supplies decoded values while the scanner preserves source spans.
fn html_pictures(
    html: &str,
    offset: usize,
    skip: &mut Option<String>,
    out: &mut Vec<Option<Picture>>,
) {
    use std::sync::LazyLock;
    static ATTR: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?i)\s+([^\s=/>]+)\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)"#).unwrap()
    });
    let mut cursor = 0;
    while out.len() <= MAX_PICTURES {
        if let Some(close) = skip {
            let Some(next) = html.as_bytes()[cursor..]
                .windows(close.len())
                .position(|s| s.eq_ignore_ascii_case(close.as_bytes()))
            else {
                break;
            };
            cursor += next + close.len();
            *skip = None;
        }
        let Some(at) = html[cursor..].find('<').map(|n| cursor + n) else {
            break;
        };
        let raw = &html[at..];
        if raw.starts_with("<!--") {
            *skip = Some("-->".into());
            cursor = at + 4;
            continue;
        }
        let mut quote = None;
        let Some(end) = raw.find(|ch| match (quote, ch) {
            (Some(q), _) if ch == q => {
                quote = None;
                false
            }
            (None, '"' | '\'') => {
                quote = Some(ch);
                false
            }
            (None, '>') => true,
            _ => false,
        }) else {
            break;
        };
        cursor = at + end + 1;
        let tag = &raw[..=end];
        let name = raw[1..=end]
            .split([' ', '/', '\n', '\t', '\r', '>'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "script" | "style" | "pre" | "code" | "textarea" | "template"
        ) {
            *skip = Some(format!("</{name}>"));
            continue;
        }
        if name != "img" {
            continue;
        }
        let Some(value) = ATTR
            .captures_iter(tag)
            .find(|cap| cap[1].eq_ignore_ascii_case("src"))
            .and_then(|cap| cap.get(2))
        else {
            continue;
        };
        let nodes = parse_html_fragment(tag);
        let Some(HtmlNode::Element(image)) = nodes.first() else {
            continue;
        };
        let Some(url) = image.attr("src") else {
            continue;
        };
        let start = offset + at;
        out.push(Some(Picture {
            url: url.to_owned(),
            caption: image.attr("alt").unwrap_or_default().to_owned(),
            span: start + value.start()..start + value.end(),
            syntax: Syntax::Html,
        }));
    }
}

pub(super) fn collect(source: &str) -> Option<Vec<Picture>> {
    let mut out = Vec::new();
    let mut skip = None;
    let mut budget = crate::storage::MAX_DOC_BYTES as usize;
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS;
    let mut events = Parser::new_ext(source, options)
        .into_offset_iter()
        .peekable();
    let mut images = Vec::new();
    let mut child_end = 0;
    while let Some((event, mut range)) = events.next() {
        match event {
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                ..
            }) => {
                // Reserve the row now so nested images retain their source
                // order. Only the closing event gives us the full caption.
                let pending = if skip.is_none() {
                    budget = budget.checked_sub(dest_url.len() + title.len())?;
                    let index = out.len();
                    out.push(None);
                    Some((index, link_type, dest_url, title))
                } else {
                    None
                };
                images.push(pending);
                // With no children, the caption ends immediately after "![".
                range.end = range.start + 2;
            }
            Event::End(TagEnd::Image) => {
                if let Some((index, kind, url, title)) = images.pop()?
                    && let Some(end) = label_end(source, child_end)
                {
                    out[index] = markdown_picture(source, range.clone(), end, kind, &url, &title);
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => {
                while let Some((Event::Html(_) | Event::InlineHtml(_), next)) = events.peek() {
                    if range.end != next.start {
                        break;
                    }
                    range.end = next.end;
                    events.next();
                }
                html_pictures(&source[range.clone()], range.start, &mut skip, &mut out);
            }
            _ => {}
        }
        child_end = range.end;
        if out.len() > MAX_PICTURES {
            return None;
        }
    }
    Some(out.into_iter().flatten().collect())
}

/// Apply replacements in one pass, rejecting overlapping or stale ranges.
pub(super) fn replace(
    source: &str,
    pictures: &[Picture],
    changes: &[(usize, String)],
) -> Option<(String, Vec<Picture>)> {
    let mut sorted = changes.iter().collect::<Vec<_>>();
    sorted.sort_unstable_by_key(|(index, _)| *index);
    let mut expected: Vec<_> = pictures.iter().map(|pic| pic.url.as_str()).collect();
    let mut text = String::with_capacity(source.len());
    let mut start = 0;
    for (index, url) in sorted {
        let item = pictures.get(*index)?;
        if url.is_empty() || url.contains(['\r', '\n', '\0']) {
            return None;
        }
        text.push_str(source.get(start..item.span.start)?);
        text.push_str(&item.replacement(url));
        expected[*index] = url;
        if text.len() as u64 > crate::storage::MAX_DOC_BYTES {
            return None;
        }
        start = item.span.end;
    }
    text.push_str(source.get(start..)?);
    if text.len() as u64 > crate::storage::MAX_DOC_BYTES {
        return None;
    }
    // Validate the rewritten destinations, including reference images. A bad
    // parse should never cause an unrelated edit to be applied to the document.
    let after = collect(&text)?;
    (after.len() == pictures.len()
        && after
            .iter()
            .enumerate()
            .all(|(i, pic)| pic.url == expected[i] && pic.caption == pictures[i].caption))
    .then_some((text, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_and_confirmations_do_not_show_credentials_or_treat_unsupported_urls_as_files() {
        let signed = "https://user:password@host.example/a.png?token=secret#fragment";
        assert_eq!(display_url(signed), "https://host.example/a.png");
        assert_eq!(display_url("data:image/png;base64,secret"), "data:…");
        assert_eq!(display_url("图注@2x.png"), "图注@2x.png");
        for url in [
            signed,
            "http://example.org/photo.png",
            "//share/photo.jpg",
            "../secret.jpg",
            "file:///a.png",
            "icon.txt",
            "data:image/png;base64,data",
        ] {
            assert!(!local_image(url), "{url}");
        }
        assert!(local_image("assets/%E4%B8%AD%E6%96%87.jpg"));
    }

    #[test]
    fn mixed_markdown_preserves_everything_but_the_image_sources() {
        let source = concat!(
            "![图 \\[注\\]|640x480](<assets/a b.png> \"说明\")\r\n\r\n",
            "<p align=\"center\"><img alt='图 > 注' width='312' src='c.png' /></p>\r\n\r\n",
            "[![链接](assets/c(d).png)](assets/c(d).png)\r\n\r\n",
            "![缩写][id] [文字][id]\r\n\r\n[id]: shared.png \"原图\"\r\n",
        );
        let pics = collect(source).unwrap();
        assert_eq!(pics.len(), 4);
        assert_eq!(pics[0].caption, r"图 \[注\]");
        assert_eq!(pics[1].caption, "图 > 注");
        let (changed, _) = replace(
            source,
            &pics,
            &[
                (3, "n.png".into()),
                (1, "https://host/image?a=1&b=2".into()),
                (2, "x(2).png".into()),
                (0, "new.png".into()),
            ],
        )
        .unwrap();
        assert!(changed.contains("![图 \\[注\\]|640x480](new.png \"说明\")\r\n"));
        assert!(changed.contains(
            "align=\"center\"><img alt='图 > 注' width='312' src=\"https://host/image?a=1&amp;b=2\""
        ));
        assert!(changed.contains("[![链接](<x(2).png>)](assets/c(d).png)"));
        assert!(changed.contains("![缩写](<n.png> \"原图\") [文字][id]"));
        assert!(changed.ends_with("[id]: shared.png \"原图\"\r\n"));
    }

    #[test]
    fn image_labels_keep_code_brackets_and_trailing_caption_text() {
        let source = concat!(
            "![示例 \x60]\x60 及后文][id] [文字][id]\r\n\r\n",
            r#"![left \] [nested] **right**](<a\>b.png> "title ](a.png)")"#,
            "\r\n\r\n[id]: a.png \"原图\"\r\n",
        );
        let pictures = collect(source).unwrap();
        assert_eq!(pictures.len(), 2);
        assert_eq!(pictures[0].caption, "示例 \x60]\x60 及后文");
        assert_eq!(pictures[1].caption, r"left \] [nested] **right**");
        let (updated, _) = replace(
            source,
            &pictures,
            &[(0, "new.png".into()), (1, "b.png".into())],
        )
        .unwrap();
        assert_eq!(
            updated,
            source
                .replacen("[id]", "(<new.png> \"原图\")", 1)
                .replace(r"<a\>b.png>", "b.png")
        );
    }

    #[test]
    fn image_replacements_consume_only_the_selected_reference_suffix() {
        let source = "![a][] ![a] ![a][b] ![](a.png)\n\n[a]: a.png\n[b]: b.png";
        let pictures = collect(source).unwrap();
        let changes = [0, 1, 2, 3].map(|i| (i, format!("{i}.png")));
        let (updated, _) = replace(source, &pictures, &changes).unwrap();
        assert_eq!(
            updated,
            "![a](<0.png>) ![a](<1.png>) ![a](<2.png>) ![](3.png)\n\n[a]: a.png\n[b]: b.png"
        );
    }

    #[test]
    fn nested_images_keep_their_rows_and_the_outer_caption() {
        let source = "![outer ![inner][]](outer.png) ![next\r\n  ](next.png)\n\n[inner]: inner.png";
        let pictures = collect(source).unwrap();
        assert_eq!(
            pictures.iter().map(|p| p.url.as_str()).collect::<Vec<_>>(),
            ["outer.png", "inner.png", "next.png"]
        );
        assert_eq!(pictures[0].caption, "outer ![inner][]");
        let (updated, _) = replace(source, &pictures, &[(0, "new.png".into())]).unwrap();
        assert_eq!(updated, source.replace("outer.png", "new.png"));
    }

    #[test]
    fn skips_examples_and_handles_more_than_one_image_per_html_block() {
        let source = "`![example](x.png)`\n\n~~~\n![example](x.png)\n~~~\n\n<!-- <img src='x'> -->\n\n<div><img src=\"a&amp;b\"><img data-src='z' src=two></div>\n";
        let pics = collect(source).unwrap();
        assert_eq!(
            pics.iter().map(|p| p.url.as_str()).collect::<Vec<_>>(),
            ["a&b", "two"]
        );
        assert!(
            replace(source, &pics, &[(1, "new.png".into())])
                .unwrap()
                .0
                .contains("data-src='z' src=\"new.png\"")
        );
        assert!(replace(source, &pics, &[(0, "a".into()), (0, "b".into())]).is_none());
    }

    #[test]
    fn raw_html_code_spanning_parser_events_cannot_queue_images() {
        let source = "Text <code>example <img src='skip.png'> ![](skip.png)</code> ![](real.png)";
        let pictures = collect(source).unwrap();
        assert_eq!(pictures.len(), 1);
        assert_eq!(pictures[0].url, "real.png");
    }

    #[test]
    fn oversized_picture_lists_are_refused_as_a_whole() {
        assert!(collect(&"![a](p.png) ".repeat(MAX_PICTURES + 1)).is_none());
    }
}
