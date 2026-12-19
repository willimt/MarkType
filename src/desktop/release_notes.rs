//! Lightweight Markdown renderer for in-app GitHub release notes.

use crate::desktop::theme::Palette;
use gpui_kit::{
    AnyElement, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ParentElement, StrikethroughStyle, Styled, StyledText, UnderlineStyle, div, px,
};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::ops::Range;

const MAX_INPUT_BYTES: usize = 64 * 1024;
const MAX_BLOCKS: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct InlineSpanStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct InlineRun {
    range: Range<usize>,
    style: InlineSpanStyle,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct InlineDoc {
    text: String,
    runs: Vec<InlineRun>,
    links: Vec<(Range<usize>, String)>,
}

impl InlineDoc {
    fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn push_text(&mut self, piece: &str, style: InlineSpanStyle) {
        if piece.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(piece);
        let end = self.text.len();
        if style != InlineSpanStyle::default() {
            if let Some(last) = self.runs.last_mut()
                && last.range.end == start
                && last.style == style
            {
                last.range.end = end;
            } else {
                self.runs.push(InlineRun {
                    range: start..end,
                    style,
                });
            }
        }
    }

    fn push_link_span(&mut self, start: usize, end: usize, url: String) {
        if end > start && is_safe_http_url(&url) {
            self.links.push((start..end, url));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum NoteBlock {
    Heading {
        level: u8,
        content: InlineDoc,
    },
    Paragraph(InlineDoc),
    ListItem {
        marker: String,
        depth: usize,
        content: InlineDoc,
    },
    CodeBlock(String),
    Quote(InlineDoc),
    Rule,
}

fn is_safe_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    trimmed.starts_with("https://") || trimmed.starts_with("http://")
}

fn truncate_utf8(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

fn parse_release_notes_blocks(markdown: &str) -> Vec<NoteBlock> {
    let capped = truncate_utf8(markdown, MAX_INPUT_BYTES);
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(capped, options);

    let mut blocks = Vec::new();
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut heading_level: Option<u8> = None;
    let mut in_code_block = false;
    let mut code_buf = String::new();
    let mut in_quote = false;
    let mut in_item = false;
    let mut item_marker = String::new();
    let mut item_doc = InlineDoc::default();
    let mut active_doc: Option<InlineDoc> = None;

    let mut bold_depth = 0usize;
    let mut italic_depth = 0usize;
    let mut strike_depth = 0usize;
    let mut link_stack: Vec<(usize, Option<String>)> = Vec::new();

    let current_style =
        |bold: usize, italic: usize, strike: usize, link: bool, code: bool| InlineSpanStyle {
            bold: bold > 0,
            italic: italic > 0,
            strike: strike > 0,
            code,
            link,
        };

    for event in parser {
        if blocks.len() >= MAX_BLOCKS {
            break;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    heading_level = Some(match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    });
                    active_doc = Some(InlineDoc::default());
                }
                Tag::Paragraph => {
                    if in_item {
                        if !item_doc.is_empty() && !item_doc.text.ends_with('\n') {
                            item_doc.push_text("\n", InlineSpanStyle::default());
                        }
                    } else {
                        active_doc = Some(InlineDoc::default());
                    }
                }
                Tag::BlockQuote(_) => {
                    in_quote = true;
                }
                Tag::CodeBlock(CodeBlockKind::Fenced(_) | CodeBlockKind::Indented) => {
                    in_code_block = true;
                    code_buf.clear();
                }
                Tag::List(start) => {
                    if in_item && !item_doc.is_empty() {
                        blocks.push(NoteBlock::ListItem {
                            marker: std::mem::take(&mut item_marker),
                            depth: list_stack.len().saturating_sub(1),
                            content: std::mem::take(&mut item_doc),
                        });
                        in_item = false;
                    }
                    list_stack.push(start);
                }
                Tag::Item => {
                    in_item = true;
                    item_doc = InlineDoc::default();
                    item_marker = match list_stack.last_mut() {
                        Some(Some(num)) => {
                            let m = format!("{num}.");
                            *num += 1;
                            m
                        }
                        _ => "•".into(),
                    };
                }
                Tag::Strong => bold_depth += 1,
                Tag::Emphasis => italic_depth += 1,
                Tag::Strikethrough => strike_depth += 1,
                Tag::Link { dest_url, .. } => {
                    let target = if in_item {
                        item_doc.text.len()
                    } else {
                        active_doc.as_ref().map_or(0, |d| d.text.len())
                    };
                    let url = dest_url.into_string();
                    link_stack.push((target, is_safe_http_url(&url).then_some(url)));
                }
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Heading(_) => {
                    let level = heading_level.take().unwrap_or(2);
                    if let Some(doc) = active_doc.take()
                        && !doc.is_empty()
                    {
                        blocks.push(NoteBlock::Heading {
                            level,
                            content: doc,
                        });
                    }
                }
                TagEnd::Paragraph => {
                    if !in_item
                        && let Some(doc) = active_doc.take()
                        && !doc.is_empty()
                    {
                        if in_quote {
                            blocks.push(NoteBlock::Quote(doc));
                        } else {
                            blocks.push(NoteBlock::Paragraph(doc));
                        }
                    }
                }
                TagEnd::BlockQuote(_) => {
                    in_quote = false;
                }
                TagEnd::CodeBlock => {
                    in_code_block = false;
                    let text = code_buf.trim_end_matches(['\r', '\n']).to_owned();
                    code_buf.clear();
                    if !text.is_empty() {
                        blocks.push(NoteBlock::CodeBlock(text));
                    }
                }
                TagEnd::List(_) => {
                    list_stack.pop();
                }
                TagEnd::Item => {
                    if in_item && !item_doc.is_empty() {
                        blocks.push(NoteBlock::ListItem {
                            marker: std::mem::take(&mut item_marker),
                            depth: list_stack.len().saturating_sub(1),
                            content: std::mem::take(&mut item_doc),
                        });
                    }
                    in_item = false;
                }
                TagEnd::Strong => bold_depth = bold_depth.saturating_sub(1),
                TagEnd::Emphasis => italic_depth = italic_depth.saturating_sub(1),
                TagEnd::Strikethrough => strike_depth = strike_depth.saturating_sub(1),
                TagEnd::Link => {
                    if let Some((start, Some(url))) = link_stack.pop() {
                        if in_item {
                            let end = item_doc.text.len();
                            item_doc.push_link_span(start, end, url);
                        } else if let Some(doc) = active_doc.as_mut() {
                            let end = doc.text.len();
                            doc.push_link_span(start, end, url);
                        }
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if in_code_block {
                    code_buf.push_str(&text);
                } else {
                    let has_link = link_stack.iter().any(|(_, url)| url.is_some());
                    let style =
                        current_style(bold_depth, italic_depth, strike_depth, has_link, false);
                    if in_item {
                        item_doc.push_text(&text, style);
                    } else if let Some(doc) = active_doc.as_mut() {
                        doc.push_text(&text, style);
                    }
                }
            }
            Event::Code(code) => {
                if in_code_block {
                    code_buf.push_str(&code);
                } else {
                    let has_link = link_stack.iter().any(|(_, url)| url.is_some());
                    let style =
                        current_style(bold_depth, italic_depth, strike_depth, has_link, true);
                    if in_item {
                        item_doc.push_text(&code, style);
                    } else if let Some(doc) = active_doc.as_mut() {
                        doc.push_text(&code, style);
                    }
                }
            }
            Event::TaskListMarker(checked) => {
                if in_item {
                    item_marker = if checked { "☑" } else { "☐" }.into();
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if in_code_block {
                    code_buf.push('\n');
                } else {
                    let style = InlineSpanStyle::default();
                    if in_item {
                        item_doc.push_text("\n", style);
                    } else if let Some(doc) = active_doc.as_mut() {
                        doc.push_text("\n", style);
                    }
                }
            }
            Event::Rule => {
                blocks.push(NoteBlock::Rule);
            }
            _ => {}
        }
    }

    if in_item && !item_doc.is_empty() {
        blocks.push(NoteBlock::ListItem {
            marker: item_marker,
            depth: list_stack.len().saturating_sub(1),
            content: item_doc,
        });
    } else if let Some(doc) = active_doc.take()
        && !doc.is_empty()
    {
        if in_quote {
            blocks.push(NoteBlock::Quote(doc));
        } else {
            blocks.push(NoteBlock::Paragraph(doc));
        }
    }
    blocks
}

fn render_inline(id: (&'static str, usize), doc: InlineDoc, pal: Palette) -> AnyElement {
    let code_bg = Palette::hsla_alpha(pal.ink, if pal.dark { 0.11 } else { 0.065 });
    let link_color = Palette::hsla(pal.accent);
    let muted_color = Palette::hsla(pal.muted);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = doc
        .runs
        .into_iter()
        .map(|run| {
            let mut hs = HighlightStyle::default();
            if run.style.bold {
                hs.font_weight = Some(FontWeight::SEMIBOLD);
            }
            if run.style.italic {
                hs.font_style = Some(FontStyle::Italic);
            }
            if run.style.strike {
                hs.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(muted_color),
                });
            }
            if run.style.code {
                hs.background_color = Some(code_bg);
            }
            if run.style.link {
                hs.color = Some(link_color);
                hs.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(link_color),
                    wavy: false,
                });
            }
            (run.range, hs)
        })
        .collect();

    let styled = StyledText::new(doc.text).with_highlights(highlights);
    if doc.links.is_empty() {
        styled.into_any_element()
    } else {
        let ranges: Vec<Range<usize>> = doc.links.iter().map(|(r, _)| r.clone()).collect();
        let urls: Vec<String> = doc.links.into_iter().map(|(_, u)| u).collect();
        InteractiveText::new(id, styled)
            .on_click(ranges, move |link_idx, _, cx| {
                if let Some(url) = urls.get(link_idx) {
                    cx.open_url(url);
                }
            })
            .into_any_element()
    }
}

pub(crate) fn render_release_notes_markdown(
    id_prefix: &'static str,
    markdown: &str,
    pal: Palette,
) -> Div {
    let blocks = parse_release_notes_blocks(markdown);
    let mut container = div().w_full().flex().flex_col().gap(px(6.0));
    for (idx, block) in blocks.into_iter().enumerate() {
        match block {
            NoteBlock::Heading { level, content } => {
                let size = match level {
                    1 => 15.0,
                    2 => 14.0,
                    _ => 13.0,
                };
                let top_pad = if idx == 0 { 0.0 } else { 6.0 };
                container = container.child(
                    div()
                        .pt(px(top_pad))
                        .text_size(px(size))
                        .line_height(px(size + 6.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(Palette::hsla(pal.ink))
                        .child(render_inline((id_prefix, idx), content, pal)),
                );
            }
            NoteBlock::Paragraph(content) => {
                container = container.child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(Palette::hsla(pal.ink))
                        .child(render_inline((id_prefix, idx), content, pal)),
                );
            }
            NoteBlock::ListItem {
                marker,
                depth,
                content,
            } => {
                let indent = (depth as f32).min(4.0) * 14.0;
                container = container.child(
                    div()
                        .pl(px(indent))
                        .flex()
                        .items_start()
                        .gap(px(7.0))
                        .text_size(px(13.0))
                        .line_height(px(19.5))
                        .child(
                            div()
                                .min_w(px(12.0))
                                .flex_shrink_0()
                                .text_color(Palette::hsla(pal.muted))
                                .child(marker),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(Palette::hsla(pal.ink))
                                .child(render_inline((id_prefix, idx), content, pal)),
                        ),
                );
            }
            NoteBlock::CodeBlock(code) => {
                container = container.child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(Palette::hsla(pal.paper))
                        .border_1()
                        .border_color(Palette::hsla_alpha(pal.border, 0.7))
                        .text_size(px(11.5))
                        .line_height(px(17.0))
                        .text_color(Palette::hsla(pal.muted))
                        .child(code),
                );
            }
            NoteBlock::Quote(content) => {
                container = container.child(
                    div()
                        .pl(px(10.0))
                        .border_l_2()
                        .border_color(Palette::hsla_alpha(pal.accent, 0.55))
                        .text_size(px(12.5))
                        .line_height(px(19.0))
                        .text_color(Palette::hsla(pal.muted))
                        .child(render_inline((id_prefix, idx), content, pal)),
                );
            }
            NoteBlock::Rule => {
                container = container.child(
                    div()
                        .my(px(4.0))
                        .w_full()
                        .h(px(1.0))
                        .bg(Palette::hsla_alpha(pal.border, 0.65)),
                );
            }
        }
    }
    container
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_lists_code_and_safe_links() {
        let md = concat!(
            "## MarkType v0.7.0\n\n",
            "- **Bold `code`** and [Docs](https://example.com/docs) and [Bad](javascript:alert(1))\n",
            "1. First\n",
            "2. Second\n\n",
            "```text\nsha256sum file.zip\n```\n",
        );
        let blocks = parse_release_notes_blocks(md);
        assert!(matches!(&blocks[0], NoteBlock::Heading { level: 2, .. }));
        match &blocks[1] {
            NoteBlock::ListItem {
                marker, content, ..
            } => {
                assert_eq!(marker, "•");
                assert!(content.text.contains("Bold code"));
                assert_eq!(content.links.len(), 1);
                assert_eq!(content.links[0].1, "https://example.com/docs");
                for pair in content.runs.windows(2) {
                    assert!(pair[0].range.end <= pair[1].range.start);
                }
            }
            other => panic!("expected list item, got {other:?}"),
        }
        assert!(matches!(
            &blocks[2],
            NoteBlock::ListItem { marker, .. } if marker == "1."
        ));
        assert!(matches!(
            &blocks[3],
            NoteBlock::ListItem { marker, .. } if marker == "2."
        ));
        assert!(matches!(
            &blocks[4],
            NoteBlock::CodeBlock(code) if code == "sha256sum file.zip"
        ));
    }
}
