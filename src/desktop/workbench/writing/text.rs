//! Markdown-aware edits. Never rebuild the document from parser events.
//! Only eligible prose ranges change, leaving untouched bytes and line endings intact.
use crate::mv_core::{document::count_document_stats, markdown::options};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TypesetOptions {
    pub space_cjk_latin: bool,
    pub fullwidth_punctuation: bool,
}

impl Default for TypesetOptions {
    fn default() -> Self {
        Self {
            space_cjk_latin: true,
            fullwidth_punctuation: true,
        }
    }
}

#[cfg(test)]
pub(super) fn sections(text: &str) -> Vec<(u8, String, usize)> {
    sections_with_offsets(text)
        .into_iter()
        .map(|(level, title, own_words, _, _)| (level, title, own_words))
        .collect()
}

/// Returns `(level, title, own_words, subtree_words, byte_offset)` for each top-level heading.
pub(super) fn sections_with_offsets(text: &str) -> Vec<(u8, String, usize, usize, usize)> {
    let mut rows: Vec<(u8, String, usize, usize, usize)> = Vec::new();
    let mut start = 0;
    let mut level = 0;
    let mut title = String::new();
    let mut depth = 0usize;
    let mut collecting = false;
    for (event, range) in Parser::new_ext(text, options()).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if let Tag::Heading { level: next, .. } = tag
                    && depth == 0
                {
                    if level > 0 {
                        let own = count_document_stats(&text[start..range.start]).words;
                        rows.push((level, std::mem::take(&mut title), own, own, start));
                    }
                    collecting = true;
                    start = range.start;
                    level = next as u8;
                }
                depth += 1;
            }
            Event::End(tag) => {
                if matches!(tag, TagEnd::Heading(_)) {
                    collecting = false;
                }
                depth = depth.saturating_sub(1);
            }
            Event::Text(t) | Event::Code(t) if collecting && title.len() < 300 => {
                title.extend(t.chars().take(300))
            }
            _ => {}
        }
    }
    if level != 0 {
        let own = count_document_stats(&text[start..]).words;
        rows.push((level, title, own, own, start));
    }
    for i in 0..rows.len() {
        let base_level = rows[i].0;
        let mut total = rows[i].2;
        for row in &rows[i + 1..] {
            if row.0 <= base_level {
                break;
            }
            total = total.saturating_add(row.2);
        }
        rows[i].3 = total;
    }
    rows
}

fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}'|'\u{4e00}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}

fn needs_cjk_latin_space(left: char, right: char) -> bool {
    (han(right) && left.is_ascii_alphanumeric()) || (han(left) && right.is_ascii_alphanumeric())
}

fn has_non_decimal_dot(word: &str) -> bool {
    let trimmed = word.trim_end();
    for (idx, _) in trimmed.match_indices('.') {
        if idx + 1 == trimmed.len() {
            continue;
        }
        let before = trimmed[..idx].chars().next_back();
        let after = trimmed[idx + 1..].chars().next();
        if !(before.is_some_and(|c| c.is_ascii_digit())
            && after.is_some_and(|c| c.is_ascii_digit()))
        {
            return true;
        }
    }
    false
}

fn tidy_text_with(text: &str, opts: TypesetOptions) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev = '\0';
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let next = chars.peek().copied().unwrap_or('\0');
        if opts.space_cjk_latin && needs_cjk_latin_space(prev, ch) {
            out.push(' ');
        }
        let value = if opts.fullwidth_punctuation
            && han(prev)
            && (han(next) || next == '\0' || next.is_whitespace())
        {
            match ch {
                ',' => '，',
                ':' => '：',
                ';' => '；',
                '?' => '？',
                '!' => '！',
                '.' => '。',
                _ => ch,
            }
        } else {
            ch
        };
        out.push(value);
        prev = ch;
    }
    out
}

#[cfg(test)]
pub(super) fn typeset(source: &str) -> String {
    typeset_with_options(source, TypesetOptions::default())
}

pub(super) fn typeset_with_options(source: &str, opts: TypesetOptions) -> String {
    if !opts.space_cjk_latin && !opts.fullwidth_punctuation {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;
    let mut skip = 0usize;
    let mut html_depth = 0usize;
    let mut inline_stack: Vec<(usize, Option<char>, Option<char>)> = Vec::new();
    let mut after_inline: Option<(usize, char)> = None;

    for (event, range) in Parser::new_ext(
        source,
        options() | pulldown_cmark::Options::ENABLE_WIKILINKS,
    )
    .into_offset_iter()
    {
        match event {
            Event::Start(
                Tag::Link { .. }
                | Tag::Image { .. }
                | Tag::CodeBlock(_)
                | Tag::HtmlBlock
                | Tag::Table(_)
                | Tag::MetadataBlock(_),
            ) => skip += 1,
            Event::End(
                TagEnd::Link
                | TagEnd::Image
                | TagEnd::CodeBlock
                | TagEnd::HtmlBlock
                | TagEnd::Table
                | TagEnd::MetadataBlock(_),
            ) => skip = skip.saturating_sub(1),
            Event::Start(Tag::Strong | Tag::Emphasis) if skip == 0 && html_depth == 0 => {
                inline_stack.push((range.start, None, None));
            }
            Event::End(TagEnd::Strong | TagEnd::Emphasis) if skip == 0 && html_depth == 0 => {
                if let Some((_, _, last_ch)) = inline_stack.pop()
                    && opts.space_cjk_latin
                    && let Some(last) = last_ch
                {
                    after_inline = Some((range.end, last));
                }
            }
            Event::InlineHtml(tag) if skip == 0 => {
                if tag.starts_with("</") {
                    html_depth = html_depth.saturating_sub(1);
                } else if !tag.starts_with("<!")
                    && !tag.ends_with("/>")
                    && !tag.starts_with("<br")
                    && !tag.starts_with("<img")
                {
                    html_depth += 1;
                }
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => {
                html_depth = 0;
                inline_stack.clear();
                after_inline = None;
            }
            Event::Code(code) if skip == 0 && html_depth == 0 && range.start >= pos => {
                if opts.space_cjk_latin {
                    if let Some(first) = code.chars().next()
                        && let Some(prev) = source[..range.start].chars().next_back()
                        && needs_cjk_latin_space(prev, first)
                    {
                        out.push_str(&source[pos..range.start]);
                        out.push(' ');
                        pos = range.start;
                    }
                    if let Some(last) = code.chars().next_back() {
                        after_inline = Some((range.end, last));
                    }
                }
            }
            Event::Text(t)
                if skip == 0
                    && html_depth == 0
                    && range.start >= pos
                    && source[range.clone()] == *t =>
            {
                if let Some((wrap_start, first, last)) = inline_stack.last_mut() {
                    if first.is_none()
                        && let Some(first_ch) = t.chars().next()
                    {
                        *first = Some(first_ch);
                        if opts.space_cjk_latin
                            && *wrap_start >= pos
                            && let Some(prev) = source[..*wrap_start].chars().next_back()
                            && needs_cjk_latin_space(prev, first_ch)
                        {
                            out.push_str(&source[pos..*wrap_start]);
                            out.push(' ');
                            pos = *wrap_start;
                        }
                    }
                    if let Some(tail) = t.chars().next_back() {
                        *last = Some(tail);
                    }
                }
                let boundary_space = if opts.space_cjk_latin
                    && let Some((end, last_inline)) = after_inline.take()
                    && range.start == end
                    && t.chars()
                        .next()
                        .is_some_and(|next_ch| needs_cjk_latin_space(last_inline, next_ch))
                {
                    true
                } else {
                    after_inline = None;
                    false
                };
                let needs_internal = t.chars().any(han);
                if !needs_internal && !boundary_space {
                    continue;
                }
                out.push_str(&source[pos..range.start]);
                if boundary_space {
                    out.push(' ');
                }
                if needs_internal {
                    // Treat path-like and URL tokens as opaque, including Unicode paths.
                    for word in t.split_inclusive(char::is_whitespace) {
                        if word.contains(['/', '\\', '@', '#', '%'])
                            || word.contains("www.")
                            || word.contains(".md")
                            || word.contains("://")
                            || has_non_decimal_dot(word)
                        {
                            out.push_str(word);
                        } else {
                            out.push_str(&tidy_text_with(word, opts));
                        }
                    }
                } else {
                    out.push_str(&t);
                }
                pos = range.end;
            }
            _ => {}
        }
    }
    out.push_str(&source[pos..]);
    out
}

pub(super) fn starter(index: usize, english: bool) -> (&'static str, &'static str) {
    match (index, english) {
        (0, false) => (
            "技术文档",
            "# 技术文档\n\n## 背景与目标\n\n## 设计方案\n\n## 验证方法\n\n## 参考资料\n",
        ),
        (1, false) => (
            "会议纪要",
            "# 会议纪要\n\n日期 {{date}}\n\n参会人\n\n## 讨论要点\n\n## 决策\n\n## 行动项\n\n- [ ] 任务 · 负责人 · 截止日期\n",
        ),
        (2, false) => (
            "阅读笔记",
            "# 阅读笔记\n\n作者与出处\n\n## 核心观点\n\n## 摘录\n\n> 原文\n\n## 我的思考\n",
        ),
        (3, false) => (
            "工作周报",
            "# 工作周报\n\n{{date}}\n\n## 本周进展\n\n## 风险与协作\n\n## 下周计划\n\n- [ ] 待办\n",
        ),
        (0, true) => (
            "Technical document",
            "# Technical document\n\n## Goals\n\n## Design\n\n## Verification\n\n## References\n",
        ),
        (1, true) => (
            "Meeting notes",
            "# Meeting notes\n\nDate {{date}}\n\nAttendees\n\n## Discussion\n\n## Decisions\n\n## Actions\n\n- [ ] Task · Owner · Due date\n",
        ),
        (2, true) => (
            "Reading notes",
            "# Reading notes\n\nAuthor and source\n\n## Key ideas\n\n## Quotes\n\n> Original passage\n\n## Reflections\n",
        ),
        _ => (
            "Weekly report",
            "# Weekly report\n\n{{date}}\n\n## Progress\n\n## Risks and dependencies\n\n## Next steps\n\n- [ ] Task\n",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typography_preserves_wiki_links_and_image_targets() {
        let s = "参见[[第1章|A组]] 和 ![[插图1.png]]";
        assert_eq!(typeset(s), s);
    }

    #[test]
    fn typography_is_idempotent_and_opaque_text_is_untouched() {
        let opaque = "---\ntitle: MarkType中文\n---\n\n~~~txt\nMarkType中文\n~~~\n\n    MarkType中文\n\n[MarkType中文](https://example.org/中文123) \u{0060}MarkType中文\u{0060} $x中文$ <kbd>Ctrl中文</kbd> https://example.org/图1\n\n|中文1|中文2|\n|---|---|\n|中A|文B|\n";
        let input = format!("{opaque}\r\n# 用MarkType写作\r\n\r\n第1章,欢迎!  \r\n");
        let expected = format!("{opaque}\r\n# 用 MarkType 写作\r\n\r\n第 1 章，欢迎！  \r\n");
        let result = typeset(&input);
        assert_eq!(result, expected);
        assert_eq!(typeset(&result), expected);
    }
    #[test]
    fn sections_count_only_top_level_headings() {
        let rows =
            sections("# 第一章\n正文\n\n> # 引言\n\n~~~\n# code\n~~~\n\n## More **text**\nbody");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1, "第一章");
        assert_eq!(rows[1], (2, "More text".into(), 3));
    }

    #[test]
    fn typography_handles_decimals_cross_node_spacing_and_option_toggles() {
        assert_eq!(typeset("版本3.2发布"), "版本 3.2 发布");
        assert_eq!(typeset("第1.2章,欢迎!"), "第 1.2 章，欢迎！");
        assert_eq!(typeset("文件foo.md在这里"), "文件foo.md在这里");

        let cross = "使用`cargo`命令与**MarkType**写作,支持*italic*文本!";
        let expected_cross = "使用 `cargo` 命令与 **MarkType** 写作，支持 *italic* 文本！";
        assert_eq!(typeset(cross), expected_cross);
        assert_eq!(typeset(expected_cross), expected_cross);

        assert_eq!(
            typeset_with_options(
                "用MarkType写作,欢迎!",
                TypesetOptions {
                    space_cjk_latin: false,
                    fullwidth_punctuation: true,
                },
            ),
            "用MarkType写作，欢迎！"
        );
        assert_eq!(
            typeset_with_options(
                "用MarkType写作,欢迎!",
                TypesetOptions {
                    space_cjk_latin: true,
                    fullwidth_punctuation: false,
                },
            ),
            "用 MarkType 写作,欢迎!"
        );
    }

    #[test]
    fn sections_with_offsets_computes_subtree_totals_and_offsets() {
        let doc = "# A\n\none two\n\n## B\n\nthree\n\n### C\n\nfour five\n\n# D\n\nsix";
        let rows = sections_with_offsets(doc);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].0, 1);
        assert_eq!(rows[0].1, "A");
        assert_eq!(rows[0].2, 3);
        assert_eq!(rows[0].3, 3 + 2 + 3);
        assert_eq!(rows[0].4, 0);

        assert_eq!(rows[1].0, 2);
        assert_eq!(rows[1].2, 2);
        assert_eq!(rows[1].3, 2 + 3);
        assert_eq!(&doc[rows[1].4..rows[1].4 + 4], "## B");

        assert_eq!(rows[3].0, 1);
        assert_eq!(rows[3].2, 2);
        assert_eq!(rows[3].3, 2);
    }
}
