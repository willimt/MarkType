//! Opening long articles. Only take this path if every line belongs to a
//! paragraph or ATX heading. Saving and editing still use the full reader.

use super::*;
use std::ops::Range;

struct ArticleBlock {
    range: Range<usize>,
    depth: u8,
    formatted: bool,
}

/// Reject anything that could start a container, definition, table delimiter,
/// fence, setext underline or other contextual block. Do this before building
/// the document so a late exception doesn't require building the tree twice.
fn article_blocks(input: &str) -> Option<Vec<ArticleBlock>> {
    let mut blocks: Vec<ArticleBlock> = Vec::new();
    let mut offset = 0;
    let mut continuing = false;
    for raw in input.split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        if line.trim_start_matches([' ', '\t']).is_empty() {
            continuing = false;
            continue;
        }
        if line.ends_with([' ', '\t', '\\']) || line.contains(['\r', '\0', '\u{feff}']) {
            return None;
        }
        let body = line.trim_start_matches('#');
        let depth = line.len() - body.len();
        let body = if depth > 0 {
            let body = body.strip_prefix(' ')?;
            if depth > 6 || body.starts_with([' ', '\t']) || body.ends_with('#') {
                return None;
            }
            body
        } else {
            let first = line.as_bytes()[0];
            if first.is_ascii_digit() {
                // Dates and quantities are ordinary prose. Ordered lists need
                // the document reader, even when they interrupt a paragraph.
                let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
                if rest.starts_with(['.', ')']) {
                    return None;
                }
            } else if first.is_ascii()
                && !first.is_ascii_alphabetic()
                && !matches!(first, b'"' | b'\'' | b'(')
            {
                return None;
            }
            line
        };
        // Inline syntax, character references, GFM links and highlights
        // are handled by the original reader on the entire enclosing block.
        let formatted = body.bytes().any(|b| {
            matches!(
                b,
                b'\\'
                    | b'*'
                    | b'_'
                    | b'~'
                    | b'`'
                    | b'['
                    | b'<'
                    | b'&'
                    | b'$'
                    | b'='
                    | b'@'
                    | b':'
                    | b'|'
                    | b'\t'
            )
        }) || (body.contains('.')
            && body
                .as_bytes()
                .windows(4)
                .any(|w| w.eq_ignore_ascii_case(b"www.")));
        let end = start + line.len();
        if continuing && depth == 0 {
            let last = blocks.last_mut()?;
            last.range.end = end;
            last.formatted |= formatted;
        } else {
            blocks.push(ArticleBlock {
                range: start..end,
                depth: depth as u8,
                formatted,
            });
        }
        continuing = depth == 0;
    }
    // Parsing many small formatted blocks separately costs more than one pass.
    let formatted_bytes: usize = blocks
        .iter()
        .filter(|b| b.formatted)
        .map(|b| b.range.len())
        .sum();
    (!blocks.is_empty() && formatted_bytes <= input.len() / 4).then_some(blocks)
}

impl MarkdownFormat {
    pub(crate) fn parse_for_open(
        &self,
        schema: &Schema,
        input: &str,
    ) -> Result<(Node, Vec<BlockSpan>), FormatError> {
        if input.len() >= 16 * 1024
            && let Some(article) = self.read_article(schema, input)
        {
            return Ok(article);
        }
        self.parse_blocks(schema, input)
    }

    fn read_article(&self, schema: &Schema, input: &str) -> Option<(Node, Vec<BlockSpan>)> {
        let article = article_blocks(input)?;
        let reader = Reader {
            schema,
            names: &self.names,
            depth: Cell::new(1),
            source: input,
            definitions: Default::default(),
        };
        let mut blocks = Vec::with_capacity(article.len());
        let mut spans = Vec::with_capacity(article.len());
        for ArticleBlock {
            range,
            depth,
            formatted,
        } in article
        {
            let source = &input[range.clone()];
            let block = if formatted {
                let (doc, local) = self.parse_blocks(schema, source).ok()?;
                if doc.child_count() != 1
                    || local.len() != 1
                    || local[0].nodes != 1
                    || local[0].range != (0..source.len())
                {
                    return None;
                }
                doc.child(0).clone()
            } else if depth == 0 {
                reader.paragraph(reader.text(source, Vec::new())).ok()?
            } else {
                let text = &source[usize::from(depth) + 1..];
                reader.heading(depth, reader.text(text, Vec::new())).ok()?
            };
            blocks.push(block);
            spans.push(BlockSpan { range, nodes: 1 });
        }
        Some((reader.document(blocks).ok()?, spans))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_editor::extensions::starter;

    #[test]
    fn article_text_and_byte_spans_match_the_full_reader() {
        let schema = starter::schema();
        let format = MarkdownFormat::default();
        let padding = "山间的晨雾渐渐散去，远处传来了钟声。".repeat(18);
        for sample in [
            "\n\n# 早晨\n\n第一段🙂\n第二行\n\n\n## 下午\n下一段",
            "First line\nNext line\n# Title\n## Second\nBody\n\n",
            "中文（括号）\n“引号”\n\n###### 结尾",
            "2026 年初\n\t \n(正文)\n\n\"Hello\"\n\n123",
            "第一个 **加粗** 和 *斜体*。\n接着是 ~~删除~~ 和 ==高亮==。",
            "Héllo ![图片](a.png) [链接](https://example.org)\n\n正文&copy;。",
            "## 标题 *强调*\n\n访问 WWW.example.org 或 https://example.org 和 a@b.com",
            "正文含 $a + b$ 与 <u>标注</u>。",
            "Text with a soft\nbreak and \\*escapes\\*",
            "## 第一部分\n\n🙂 emoji\n\n正常行\n\n",
        ] {
            let input = format!("{padding}\n\n{sample}");
            let actual = format.read_article(&schema, &input).expect(sample);
            assert_eq!(
                actual,
                format.parse_blocks(&schema, &input).unwrap(),
                "{sample}"
            );
        }
    }

    #[test]
    fn contextual_blocks_and_ambiguous_whitespace_use_the_full_reader() {
        let schema = starter::schema();
        let format = MarkdownFormat::default();
        for sample in [
            "# Title #",
            "####### Not a heading",
            "#  Indented",
            "Title\n===",
            "A\n- item",
            "1. ordered",
            "> quote",
            "---",
            "~~~\ncode\n~~~",
            "正文\n\n[label]: https://example.org",
            "Header|Column\n:---|---:",
            "正文  \n换行",
            "正文\\\n换行",
            "正文\r换行",
            "正文\0替换",
            "    code",
            "<div>html</div>",
            "+++\ntitle='T'\n+++",
        ] {
            let input = format!("普通段落\n\n{sample}\n");
            assert!(article_blocks(&input).is_none(), "{sample}");
        }
        let input = format!("{}\n\n[link]: url\n", "正文 [link]。\n\n".repeat(1300));
        assert_eq!(
            format.parse_for_open(&schema, &input).unwrap(),
            format.parse_blocks(&schema, &input).unwrap()
        );
    }
}
