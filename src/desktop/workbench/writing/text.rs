//! Markdown-aware edits. Never rebuild the document from parser events.
//! Only eligible prose ranges change, leaving untouched bytes and line endings intact.
use crate::mv_core::{document::count_document_stats, markdown::options};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

pub(super) fn sections(text: &str) -> Vec<(u8, String, usize)> {
    let mut rows = Vec::new();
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
                        rows.push((
                            level,
                            std::mem::take(&mut title),
                            count_document_stats(&text[start..range.start]).words,
                        ));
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
        rows.push((level, title, count_document_stats(&text[start..]).words));
    }
    rows
}

fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}'|'\u{4e00}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}

fn tidy_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev = '\0';
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let next = chars.peek().copied().unwrap_or('\0');
        if (han(ch) && prev.is_ascii_alphanumeric()) || (han(prev) && ch.is_ascii_alphanumeric()) {
            out.push(' ');
        }
        let value = if han(prev) && (han(next) || next == '\0' || next.is_whitespace()) {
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

pub(super) fn typeset(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut pos = 0;
    let mut skip = 0usize;
    let mut html_depth = 0usize;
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
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => html_depth = 0,
            Event::Text(t)
                if skip == 0
                    && html_depth == 0
                    && range.start >= pos
                    && source[range.clone()] == *t =>
            {
                // Treat path-like and URL tokens as opaque, including Unicode paths.
                if !t.chars().any(han) {
                    continue;
                }
                out.push_str(&source[pos..range.start]);
                for word in t.split_inclusive(char::is_whitespace) {
                    if word.contains(['/', '\\', '@', '#', '%'])
                        || word.contains("www.")
                        || word.contains(".md")
                        || word.contains("://")
                        || word.contains('.') && !word.trim_end().ends_with('.')
                    {
                        out.push_str(word);
                    } else {
                        out.push_str(&tidy_text(word));
                    }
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
}
