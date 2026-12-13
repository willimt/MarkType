//! Parser-confirmed Markdown syntax range discovery.
//!
//! `Syntax::parse` records byte ranges into canonical UTF-8 source without ever
//! mutating or re-serializing user text.

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, MetadataBlockKind, Options, Parser, Tag,
    TagEnd,
};
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub highlight: bool,
    pub math: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineSpan {
    pub full: Range<usize>,
    pub body: Range<usize>,
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadingInfo {
    pub level: u8,
    pub full: Range<usize>,
    pub marker: Range<usize>,
    pub body: Range<usize>,
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim().to_ascii_uppercase().as_str() {
            "NOTE" => Some(Self::Note),
            "TIP" => Some(Self::Tip),
            "IMPORTANT" => Some(Self::Important),
            "WARNING" => Some(Self::Warning),
            "CAUTION" => Some(Self::Caution),
            _ => None,
        }
    }

    pub fn from_pulldown(kind: BlockQuoteKind) -> Self {
        match kind {
            BlockQuoteKind::Note => Self::Note,
            BlockQuoteKind::Tip => Self::Tip,
            BlockQuoteKind::Important => Self::Important,
            BlockQuoteKind::Warning => Self::Warning,
            BlockQuoteKind::Caution => Self::Caution,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "NOTE",
            Self::Tip => "TIP",
            Self::Important => "IMPORTANT",
            Self::Warning => "WARNING",
            Self::Caution => "CAUTION",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuoteInfo {
    pub full: Range<usize>,
    pub callout: Option<CalloutKind>,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItemInfo {
    pub full: Range<usize>,
    pub line_start: usize,
    pub depth: usize,
    pub ordered: bool,
    pub marker_range: Range<usize>,
    pub task: Option<(Range<usize>, bool)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlockInfo {
    pub full: Range<usize>,
    pub opening: Range<usize>,
    pub body: Range<usize>,
    pub closing: Range<usize>,
    pub language: String,
    pub is_fenced: bool,
    pub is_mermaid: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableAlign {
    #[default]
    None,
    Left,
    Center,
    Right,
}

impl From<Alignment> for TableAlign {
    fn from(value: Alignment) -> Self {
        match value {
            Alignment::None => Self::None,
            Alignment::Left => Self::Left,
            Alignment::Center => Self::Center,
            Alignment::Right => Self::Right,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCellSpan {
    pub slot: Range<usize>,
    pub content: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableInfo {
    pub full: Range<usize>,
    pub lines: Vec<Range<usize>>,
    pub alignments: Vec<TableAlign>,
    pub header_cells: Vec<String>,
    pub header_raw: Vec<String>,
    pub header_spans: Vec<TableCellSpan>,
    pub body_rows: Vec<Vec<String>>,
    pub body_raw: Vec<Vec<String>>,
    pub body_spans: Vec<Vec<TableCellSpan>>,
}

impl TableInfo {
    pub fn row_count(&self) -> usize {
        1 + self.body_rows.len()
    }

    pub fn col_count(&self) -> usize {
        self.header_cells.len().max(1)
    }

    pub fn cell_span(&self, row: usize, col: usize) -> Option<&TableCellSpan> {
        if row == 0 {
            self.header_spans.get(col)
        } else {
            self.body_spans.get(row - 1).and_then(|r| r.get(col))
        }
    }

    pub fn cell_at_offset(&self, offset: usize) -> Option<(usize, usize, &TableCellSpan)> {
        for (col, sp) in self.header_spans.iter().enumerate() {
            if sp.slot.start <= offset && offset <= sp.slot.end {
                return Some((0, col, sp));
            }
        }
        for (r_idx, row) in self.body_spans.iter().enumerate() {
            for (col, sp) in row.iter().enumerate() {
                if sp.slot.start <= offset && offset <= sp.slot.end {
                    return Some((r_idx + 1, col, sp));
                }
            }
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    pub full: Range<usize>,
    pub url: String,
    pub alt: String,
    pub standalone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayMathInfo {
    pub full: Range<usize>,
    pub body: Range<usize>,
    pub latex: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontmatterInfo {
    pub full: Range<usize>,
    pub yaml: Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Syntax {
    pub headings: Vec<HeadingInfo>,
    pub inlines: Vec<InlineSpan>,
    pub codes: Vec<CodeBlockInfo>,
    pub tables: Vec<TableInfo>,
    pub quotes: Vec<QuoteInfo>,
    pub list_items: Vec<ListItemInfo>,
    pub images: Vec<ImageInfo>,
    pub display_maths: Vec<DisplayMathInfo>,
    pub hrs: Vec<Range<usize>>,
    pub frontmatter: Option<FrontmatterInfo>,
}

fn pulldown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_GFM
}

fn line_bounds(source: &str, at: usize) -> Range<usize> {
    let clamped = crate::document::clamp_to_char_boundary(source, at);
    let start = source[..clamped].rfind('\n').map_or(0, |i| i + 1);
    let end = source[clamped..]
        .find('\n')
        .map_or(source.len(), |i| clamped + i);
    start..end
}

fn find_inner_body(
    full_slice: &str,
    start_offset: usize,
    open_pat: &str,
    close_pat: &str,
) -> Range<usize> {
    if full_slice.starts_with(open_pat)
        && full_slice.ends_with(close_pat)
        && full_slice.len() >= open_pat.len() + close_pat.len()
    {
        (start_offset + open_pat.len())..(start_offset + full_slice.len() - close_pat.len())
    } else {
        start_offset..(start_offset + full_slice.len())
    }
}

fn heading_level_num(level: pulldown_cmark::HeadingLevel) -> u8 {
    match level {
        pulldown_cmark::HeadingLevel::H1 => 1,
        pulldown_cmark::HeadingLevel::H2 => 2,
        pulldown_cmark::HeadingLevel::H3 => 3,
        pulldown_cmark::HeadingLevel::H4 => 4,
        pulldown_cmark::HeadingLevel::H5 => 5,
        pulldown_cmark::HeadingLevel::H6 => 6,
    }
}

impl Syntax {
    pub fn parse(source: &str) -> Self {
        let mut syntax = Self::default();
        if source.is_empty() {
            return syntax;
        }

        let mut heading_stack: Vec<(u8, Range<usize>, String)> = Vec::new();
        let mut quote_depth = 0usize;
        let mut list_stack: Vec<bool> = Vec::new();
        struct ActiveListItem {
            range: Range<usize>,
            depth: usize,
            ordered: bool,
            task: Option<(Range<usize>, bool)>,
        }
        let mut active_items: Vec<ActiveListItem> = Vec::new();
        let mut in_code: Option<(Range<usize>, String, bool, Range<usize>)> = None;
        let mut in_metadata: Option<Range<usize>> = None;

        // Inline tag stack: (tag_kind, start_byte, url)
        #[derive(Clone, Debug)]
        enum InlineKind {
            Bold,
            Italic,
            Strike,
            Link(String),
        }
        let mut inline_stack: Vec<(InlineKind, usize)> = Vec::new();
        let mut in_image: Option<(usize, String, String)> = None;

        // Table tracking
        struct PendingTable {
            full: Range<usize>,
            alignments: Vec<TableAlign>,
            in_head: bool,
            head: Vec<String>,
            head_raw: Vec<String>,
            head_spans: Vec<TableCellSpan>,
            rows: Vec<Vec<String>>,
            rows_raw: Vec<Vec<String>>,
            rows_spans: Vec<Vec<TableCellSpan>>,
            current_row: Vec<String>,
            current_row_raw: Vec<String>,
            current_row_spans: Vec<TableCellSpan>,
            current_cell: String,
            in_cell: bool,
        }
        let mut pending_table: Option<PendingTable> = None;

        let parser = Parser::new_ext(source, pulldown_options()).into_offset_iter();
        for (event, range) in parser {
            match event {
                Event::Start(Tag::MetadataBlock(
                    MetadataBlockKind::YamlStyle | MetadataBlockKind::PlusesStyle,
                )) => {
                    in_metadata = Some(range);
                }
                Event::End(TagEnd::MetadataBlock(_)) => {
                    if let Some(full) = in_metadata.take() {
                        let slice = &source[full.clone()];
                        let first_nl = slice.find('\n').map_or(0, |i| i + 1);
                        let last_nl = slice.rfind('\n').unwrap_or(slice.len());
                        let yaml_start = full.start + first_nl;
                        let yaml_end = (full.start + last_nl).max(yaml_start);
                        syntax.frontmatter = Some(FrontmatterInfo {
                            full,
                            yaml: yaml_start..yaml_end,
                        });
                    }
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    heading_stack.push((heading_level_num(level), range, String::new()));
                }
                Event::End(TagEnd::Heading(_)) => {
                    if let Some((lvl, full, title)) = heading_stack.pop() {
                        let line = line_bounds(source, full.start);
                        let line_slice = &source[line.clone()];
                        let trimmed = line_slice.trim_start();
                        let leading_ws = line_slice.len() - trimmed.len();
                        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
                        let after_hashes = trimmed[hashes..]
                            .bytes()
                            .take_while(|&b| b == b' ' || b == b'\t')
                            .count();
                        let marker_end =
                            (line.start + leading_ws + hashes + after_hashes).min(line.end);
                        let marker = line.start..marker_end;
                        let body = marker_end..line.end;
                        if hashes > 0 {
                            syntax.headings.push(HeadingInfo {
                                level: lvl,
                                full: line,
                                marker,
                                body,
                                title: title.trim().to_owned(),
                            });
                        }
                    }
                }
                Event::Start(Tag::BlockQuote(kind)) => {
                    quote_depth += 1;
                    let callout = kind.map(CalloutKind::from_pulldown);
                    syntax.quotes.push(QuoteInfo {
                        full: range,
                        callout,
                        depth: quote_depth,
                    });
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    quote_depth = quote_depth.saturating_sub(1);
                }
                Event::Start(Tag::List(start_num)) => {
                    list_stack.push(start_num.is_some());
                }
                Event::End(TagEnd::List(_)) => {
                    list_stack.pop();
                }
                Event::Start(Tag::Item) => {
                    let depth = list_stack.len();
                    let ordered = list_stack.last().copied().unwrap_or(false);
                    active_items.push(ActiveListItem {
                        range,
                        depth,
                        ordered,
                        task: None,
                    });
                }
                Event::TaskListMarker(checked) => {
                    // `range` points directly to `[ ]` or `[x]`
                    if let Some(item) = active_items.last_mut() {
                        item.task = Some((range.clone(), checked));
                    }
                }
                Event::End(TagEnd::Item) => {
                    if let Some(ActiveListItem {
                        range: full,
                        depth,
                        ordered,
                        task,
                    }) = active_items.pop()
                    {
                        let line = line_bounds(source, full.start);
                        let line_str = &source[line.clone()];
                        let indent = line_str
                            .bytes()
                            .take_while(|&b| b == b' ' || b == b'\t')
                            .count();
                        let after_indent = &line_str[indent..];
                        let marker_len = if ordered {
                            let digits = after_indent
                                .bytes()
                                .take_while(|b| b.is_ascii_digit())
                                .count();
                            let sep = after_indent.as_bytes().get(digits).copied();
                            if digits > 0 && matches!(sep, Some(b'.' | b')')) {
                                let sp = after_indent[digits + 1..]
                                    .bytes()
                                    .take_while(|&b| b == b' ')
                                    .count();
                                indent + digits + 1 + sp
                            } else {
                                indent
                            }
                        } else if matches!(
                            after_indent.as_bytes().first(),
                            Some(b'-' | b'*' | b'+')
                        ) {
                            let sp = after_indent[1..].bytes().take_while(|&b| b == b' ').count();
                            indent + 1 + sp
                        } else {
                            indent
                        };
                        let marker_range = line.start..(line.start + marker_len).min(line.end);
                        syntax.list_items.push(ListItemInfo {
                            full,
                            line_start: line.start,
                            depth,
                            ordered,
                            marker_range,
                            task,
                        });
                    }
                }
                Event::Start(Tag::CodeBlock(kind)) => {
                    let (language, is_fenced) = match kind {
                        CodeBlockKind::Fenced(info) => {
                            let lang = info.split_whitespace().next().unwrap_or("").to_owned();
                            (lang, true)
                        }
                        CodeBlockKind::Indented => (String::new(), false),
                    };
                    let open_line = line_bounds(source, range.start);
                    in_code = Some((range, language, is_fenced, open_line));
                }
                Event::End(TagEnd::CodeBlock) => {
                    if let Some((full, language, is_fenced, opening)) = in_code.take() {
                        let body_start = if is_fenced {
                            (opening.end + 1).min(full.end)
                        } else {
                            full.start
                        };
                        let mut closing_start = full.end;
                        let mut closing_end = full.end;
                        if is_fenced {
                            let trimmed_end =
                                source[..full.end].trim_end_matches(['\n', '\r']).len();
                            let last_line = line_bounds(source, trimmed_end.saturating_sub(1));
                            let last_str = source[last_line.clone()].trim();
                            if last_line.start > opening.start
                                && (last_str.starts_with("```") || last_str.starts_with("~~~"))
                            {
                                closing_start = last_line.start;
                                closing_end = last_line.end;
                            }
                        }
                        let body_end = closing_start.max(body_start);
                        let is_mermaid = language.eq_ignore_ascii_case("mermaid");
                        syntax.codes.push(CodeBlockInfo {
                            full,
                            opening,
                            body: body_start..body_end,
                            closing: closing_start..closing_end,
                            language,
                            is_fenced,
                            is_mermaid,
                        });
                    }
                }
                Event::Start(Tag::Table(aligns)) => {
                    pending_table = Some(PendingTable {
                        full: range,
                        alignments: aligns.into_iter().map(TableAlign::from).collect(),
                        in_head: false,
                        head: Vec::new(),
                        head_raw: Vec::new(),
                        head_spans: Vec::new(),
                        rows: Vec::new(),
                        rows_raw: Vec::new(),
                        rows_spans: Vec::new(),
                        current_row: Vec::new(),
                        current_row_raw: Vec::new(),
                        current_row_spans: Vec::new(),
                        current_cell: String::new(),
                        in_cell: false,
                    });
                }
                Event::Start(Tag::TableHead) => {
                    if let Some(t) = pending_table.as_mut() {
                        t.in_head = true;
                        t.current_row.clear();
                        t.current_row_raw.clear();
                        t.current_row_spans.clear();
                    }
                }
                Event::End(TagEnd::TableHead) => {
                    if let Some(t) = pending_table.as_mut() {
                        t.head = std::mem::take(&mut t.current_row);
                        t.head_raw = std::mem::take(&mut t.current_row_raw);
                        t.head_spans = std::mem::take(&mut t.current_row_spans);
                        t.in_head = false;
                    }
                }
                Event::Start(Tag::TableRow) => {
                    if let Some(t) = pending_table.as_mut() {
                        t.current_row.clear();
                        t.current_row_raw.clear();
                        t.current_row_spans.clear();
                    }
                }
                Event::End(TagEnd::TableRow) => {
                    if let Some(t) = pending_table.as_mut() {
                        let row = std::mem::take(&mut t.current_row);
                        let row_raw = std::mem::take(&mut t.current_row_raw);
                        let row_spans = std::mem::take(&mut t.current_row_spans);
                        t.rows.push(row);
                        t.rows_raw.push(row_raw);
                        t.rows_spans.push(row_spans);
                    }
                }
                Event::Start(Tag::TableCell) => {
                    if let Some(t) = pending_table.as_mut() {
                        t.current_cell.clear();
                        t.in_cell = true;
                    }
                }
                Event::End(TagEnd::TableCell) => {
                    if let Some(t) = pending_table.as_mut() {
                        let cell = std::mem::take(&mut t.current_cell).trim().to_owned();
                        let span = compute_table_cell_span(source, range.clone());
                        let s = source[span.slot.clone()].trim();
                        t.current_row.push(cell);
                        t.current_row_raw.push(s.to_owned());
                        t.current_row_spans.push(span);
                        t.in_cell = false;
                    }
                }
                Event::End(TagEnd::Table) => {
                    if let Some(t) = pending_table.take() {
                        let mut lines = Vec::new();
                        let mut pos = t.full.start;
                        while pos < t.full.end {
                            let lb = line_bounds(source, pos);
                            lines.push(lb.clone());
                            pos = lb.end + 1;
                        }
                        syntax.tables.push(TableInfo {
                            full: t.full,
                            lines,
                            alignments: t.alignments,
                            header_cells: t.head,
                            header_raw: t.head_raw,
                            header_spans: t.head_spans,
                            body_rows: t.rows,
                            body_raw: t.rows_raw,
                            body_spans: t.rows_spans,
                        });
                    }
                }
                Event::Start(Tag::Strong) => {
                    inline_stack.push((InlineKind::Bold, range.start));
                }
                Event::End(TagEnd::Strong) => {
                    if let Some((InlineKind::Bold, _)) = inline_stack.pop() {
                        let slice = &source[range.clone()];
                        let delim = if slice.starts_with("__") { "__" } else { "**" };
                        let body = find_inner_body(slice, range.start, delim, delim);
                        syntax.inlines.push(InlineSpan {
                            full: range,
                            body,
                            style: Style {
                                bold: true,
                                ..Style::default()
                            },
                        });
                    }
                }
                Event::Start(Tag::Emphasis) => {
                    inline_stack.push((InlineKind::Italic, range.start));
                }
                Event::End(TagEnd::Emphasis) => {
                    if let Some((InlineKind::Italic, _)) = inline_stack.pop() {
                        let slice = &source[range.clone()];
                        let delim = if slice.starts_with('_') { "_" } else { "*" };
                        let body = find_inner_body(slice, range.start, delim, delim);
                        syntax.inlines.push(InlineSpan {
                            full: range,
                            body,
                            style: Style {
                                italic: true,
                                ..Style::default()
                            },
                        });
                    }
                }
                Event::Start(Tag::Strikethrough) => {
                    inline_stack.push((InlineKind::Strike, range.start));
                }
                Event::End(TagEnd::Strikethrough) => {
                    if let Some((InlineKind::Strike, _)) = inline_stack.pop() {
                        let slice = &source[range.clone()];
                        let delim = if slice.starts_with("~~") { "~~" } else { "~" };
                        let body = find_inner_body(slice, range.start, delim, delim);
                        syntax.inlines.push(InlineSpan {
                            full: range,
                            body,
                            style: Style {
                                strike: true,
                                ..Style::default()
                            },
                        });
                    }
                }
                Event::Start(Tag::Link { dest_url, .. }) => {
                    inline_stack.push((InlineKind::Link(dest_url.to_string()), range.start));
                }
                Event::End(TagEnd::Link) => {
                    if let Some((InlineKind::Link(url), _)) = inline_stack.pop() {
                        let slice = &source[range.clone()];
                        let body = if let Some(close_bracket) = slice.find("](") {
                            if slice.starts_with('[') && slice.ends_with(')') {
                                (range.start + 1)..(range.start + close_bracket)
                            } else {
                                range.clone()
                            }
                        } else {
                            range.clone()
                        };
                        syntax.inlines.push(InlineSpan {
                            full: range,
                            body,
                            style: Style {
                                link: Some(url),
                                ..Style::default()
                            },
                        });
                    }
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    in_image = Some((range.start, dest_url.to_string(), String::new()));
                }
                Event::End(TagEnd::Image) => {
                    if let Some((_, url, alt)) = in_image.take() {
                        let line = line_bounds(source, range.start);
                        let standalone =
                            source[line.clone()].trim() == source[range.clone()].trim();
                        syntax.images.push(ImageInfo {
                            full: range,
                            url,
                            alt,
                            standalone,
                        });
                    }
                }
                Event::Code(text) => {
                    if let Some(t) = pending_table.as_mut().filter(|t| t.in_cell) {
                        t.current_cell.push_str(&text);
                    }
                    if let Some((_, title, _)) =
                        heading_stack.last_mut().map(|h| (&h.0, &mut h.2, &h.1))
                    {
                        title.push_str(&text);
                    }
                    let slice = &source[range.clone()];
                    let ticks = slice.bytes().take_while(|&b| b == b'`').count();
                    let mut body = if ticks > 0 && slice.len() >= ticks * 2 {
                        (range.start + ticks)..(range.end - ticks)
                    } else {
                        range.clone()
                    };
                    let inner = &source[body.clone()];
                    if inner.len() >= 2
                        && inner.starts_with(' ')
                        && inner.ends_with(' ')
                        && inner.bytes().any(|b| b != b' ')
                    {
                        body = (body.start + 1)..(body.end - 1);
                    }
                    syntax.inlines.push(InlineSpan {
                        full: range,
                        body,
                        style: Style {
                            code: true,
                            ..Style::default()
                        },
                    });
                }
                Event::InlineMath(latex) => {
                    if let Some(t) = pending_table.as_mut().filter(|t| t.in_cell) {
                        t.current_cell.push('$');
                        t.current_cell.push_str(&latex);
                        t.current_cell.push('$');
                    }
                    let slice = &source[range.clone()];
                    let body = find_inner_body(slice, range.start, "$", "$");
                    syntax.inlines.push(InlineSpan {
                        full: range,
                        body,
                        style: Style {
                            math: true,
                            ..Style::default()
                        },
                    });
                }
                Event::DisplayMath(latex) => {
                    let slice = &source[range.clone()];
                    let trimmed = slice.trim();
                    let body =
                        if trimmed.starts_with("$$") && trimmed.ends_with("$$") && slice.len() >= 4
                        {
                            let open = slice.find("$$").map_or(0, |i| i + 2);
                            let close = slice.rfind("$$").unwrap_or(slice.len());
                            let s = (range.start + open).min(range.end);
                            let e = (range.start + close).max(s);
                            s..e
                        } else {
                            range.clone()
                        };
                    syntax.display_maths.push(DisplayMathInfo {
                        full: range,
                        body,
                        latex: latex.to_string(),
                    });
                }
                Event::Text(text) => {
                    if let Some(h) = heading_stack.last_mut() {
                        h.2.push_str(&text);
                    }
                    if let Some(t) = pending_table.as_mut().filter(|t| t.in_cell) {
                        t.current_cell.push_str(&text);
                    }
                    if let Some((_, _, alt)) = in_image.as_mut() {
                        alt.push_str(&text);
                    }
                }
                Event::Rule => {
                    syntax.hrs.push(line_bounds(source, range.start));
                }
                _ => {}
            }
        }

        // Supplement `==highlight==` outside code blocks & frontmatter
        detect_highlights(source, &mut syntax);
        syntax.inlines.sort_by_key(|s| (s.full.start, s.full.end));
        syntax
    }

    pub fn code_at(&self, offset: usize) -> Option<(usize, &CodeBlockInfo)> {
        self.codes
            .iter()
            .enumerate()
            .find(|(_, c)| c.full.start <= offset && offset <= c.full.end)
    }

    pub fn table_at(&self, offset: usize) -> Option<(usize, &TableInfo)> {
        self.tables
            .iter()
            .enumerate()
            .find(|(_, t)| t.full.start <= offset && offset <= t.full.end)
    }

    pub fn display_math_at(&self, offset: usize) -> Option<(usize, &DisplayMathInfo)> {
        self.display_maths
            .iter()
            .enumerate()
            .find(|(_, m)| m.full.start <= offset && offset <= m.full.end)
    }

    pub fn table_cell_at(&self, offset: usize) -> Option<(usize, usize, usize, TableCellSpan)> {
        for (t_idx, table) in self.tables.iter().enumerate() {
            if offset >= table.full.start
                && offset <= table.full.end
                && let Some((row, col, span)) = table.cell_at_offset(offset)
            {
                return Some((t_idx, row, col, span.clone()));
            }
        }
        None
    }

    pub fn heading_on_line(&self, line_start: usize) -> Option<&HeadingInfo> {
        self.headings.iter().find(|h| h.full.start == line_start)
    }
}

pub fn compute_table_cell_span(source: &str, range: Range<usize>) -> TableCellSpan {
    let mut s = crate::document::clamp_to_char_boundary(source, range.start);
    let mut e = crate::document::clamp_to_char_boundary(source, range.end).max(s);
    let bytes = source.as_bytes();

    while s < e && matches!(bytes[s], b'\r' | b'\n') {
        s += 1;
    }
    while e > s && matches!(bytes[e - 1], b'\r' | b'\n') {
        e -= 1;
    }

    // Strip optional leading spaces/tabs before a single leading pipe `|`
    let mut lead_ws = s;
    while lead_ws < e && matches!(bytes[lead_ws], b' ' | b'\t') {
        lead_ws += 1;
    }
    if lead_ws < e && bytes[lead_ws] == b'|' {
        s = lead_ws + 1;
    }

    // Strip optional trailing spaces/tabs after a single trailing unescaped pipe `|`
    let mut trail_ws = e;
    while trail_ws > s && matches!(bytes[trail_ws - 1], b' ' | b'\t') {
        trail_ws -= 1;
    }
    if trail_ws > s && bytes[trail_ws - 1] == b'|' {
        let mut backslashes = 0usize;
        let mut idx = trail_ws - 1;
        while idx > s && bytes[idx - 1] == b'\\' {
            backslashes += 1;
            idx -= 1;
        }
        if backslashes.is_multiple_of(2) {
            e = trail_ws - 1;
        }
    }

    let slot = s..e;
    let mut cs = s;
    let mut ce = e;
    if cs < ce && bytes[cs] == b' ' {
        cs += 1;
    }
    if ce > cs && bytes[ce - 1] == b' ' {
        ce -= 1;
    }
    TableCellSpan {
        slot,
        content: cs..ce,
    }
}

fn detect_highlights(source: &str, syntax: &mut Syntax) {
    let bytes = source.as_bytes();
    let mut i = 0usize;
    while i + 4 <= bytes.len() {
        if bytes[i] == b'=' && bytes[i + 1] == b'=' {
            // Skip if inside code block or inline code or frontmatter
            let inside_code = syntax.codes.iter().any(|c| c.full.contains(&i))
                || syntax
                    .inlines
                    .iter()
                    .any(|s| (s.style.code || s.style.math) && s.full.contains(&i))
                || syntax
                    .frontmatter
                    .as_ref()
                    .is_some_and(|fm| fm.full.contains(&i));
            if !inside_code && let Some(rel_end) = source[i + 2..].find("==") {
                let close = i + 2 + rel_end;
                if close > i + 2 && !source[i + 2..close].contains('\n') {
                    syntax.inlines.push(InlineSpan {
                        full: i..(close + 2),
                        body: (i + 2)..close,
                        style: Style {
                            highlight: true,
                            ..Style::default()
                        },
                    });
                    i = close + 2;
                    continue;
                }
            }
        }
        i += 1;
        while i < bytes.len() && !source.is_char_boundary(i) {
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_inlines_tasks_tables_callouts_math_and_mermaid() {
        let md = "---\ntitle: 测试文档\nauthor: MarkType\n---\n\n# 一级标题\n\n正文包含 **粗体**、*斜体*、~~删除~~、`code`、==高亮==、$E=mc^2$ 与 [链接](https://example.com)。\n\n- [x] 已完成任务\n- [ ] 待办任务\n\n> [!TIP]\n> 这是一条提示块。\n\n| 列A | 列B |\n| :--- | ---: |\n| 左 | 右 |\n\n```mermaid\ngraph TD;\n  A-->B;\n```\n\n$$\n\\frac{a}{b}\n$$\n";
        let syn = Syntax::parse(md);
        assert!(syn.frontmatter.is_some());
        assert_eq!(syn.headings.len(), 1);
        assert_eq!(syn.headings[0].level, 1);
        assert_eq!(syn.headings[0].title, "一级标题");
        assert!(syn.inlines.iter().any(|s| s.style.bold));
        assert!(syn.inlines.iter().any(|s| s.style.italic));
        assert!(syn.inlines.iter().any(|s| s.style.strike));
        assert!(syn.inlines.iter().any(|s| s.style.code));
        assert!(syn.inlines.iter().any(|s| s.style.highlight));
        assert!(syn.inlines.iter().any(|s| s.style.math));
        assert!(syn.inlines.iter().any(|s| s.style.link.is_some()));
        assert_eq!(syn.list_items.len(), 2);
        assert_eq!(syn.list_items[0].task.as_ref().map(|t| t.1), Some(true));
        assert_eq!(syn.list_items[1].task.as_ref().map(|t| t.1), Some(false));
        assert_eq!(syn.quotes[0].callout, Some(CalloutKind::Tip));
        assert_eq!(syn.tables.len(), 1);
        assert_eq!(syn.tables[0].header_cells, vec!["列A", "列B"]);
        assert_eq!(syn.codes.len(), 1);
        assert!(syn.codes[0].is_mermaid);
        assert_eq!(syn.display_maths.len(), 1);
    }

    #[test]
    fn unclosed_fenced_code_with_multibyte_utf8_never_panics() {
        let md = "```rust\nlet s = \"中文\";";
        let syn = Syntax::parse(md);
        assert_eq!(syn.codes.len(), 1);
        assert_eq!(&md[syn.codes[0].body.clone()], "let s = \"中文\";");
    }

    #[test]
    fn nested_list_preserves_both_outer_and_inner_items() {
        let md = "- 外层一\n  - 内层A\n  - 内层B\n- 外层二\n";
        let syn = Syntax::parse(md);
        assert_eq!(syn.list_items.len(), 4);
    }

    #[test]
    fn code_span_strips_commonmark_padding_and_table_preserves_raw_cells() {
        let md = "输入 `` ` `` 包裹\n\n| 模块 | 快捷键 |\n| :--- | :--- |\n| 面板 | `Ctrl+P` |\n";
        let syn = Syntax::parse(md);
        assert_eq!(syn.inlines.len(), 2);
        assert_eq!(&md[syn.inlines[0].body.clone()], "`");
        assert_eq!(syn.tables[0].header_raw, vec!["模块", "快捷键"]);
        assert_eq!(syn.tables[0].body_raw, vec![vec!["面板", "`Ctrl+P`"]]);
    }

    #[test]
    fn table_cell_spans_handle_padding_empty_cells_and_escaped_pipes() {
        let md = "| 模块 | 快捷键 | 备注 |\n| :--- | :--- | :--- |\n| 面板  | `Ctrl+P` | a \\| b |\n|  |   | | |\n||x|\n";
        let syn = Syntax::parse(md);
        assert_eq!(syn.tables.len(), 1);
        let tbl = &syn.tables[0];
        assert_eq!(tbl.row_count(), 4);
        assert_eq!(tbl.col_count(), 3);

        // Header cells
        let h0 = tbl.cell_span(0, 0).unwrap();
        assert_eq!(&md[h0.content.clone()], "模块");
        assert_eq!(&md[h0.slot.clone()], " 模块 ");

        // Trailing space typed in cell is preserved inside content!
        let r1c0 = tbl.cell_span(1, 0).unwrap();
        assert_eq!(&md[r1c0.content.clone()], "面板 ");

        let r1c1 = tbl.cell_span(1, 1).unwrap();
        assert_eq!(&md[r1c1.content.clone()], "`Ctrl+P`");

        // Escaped pipe is not stripped as a cell boundary
        let r1c2 = tbl.cell_span(1, 2).unwrap();
        assert_eq!(&md[r1c2.content.clone()], "a \\| b");

        // Empty cells: `|  |`, `|   |`, `| |`
        let r2c0 = tbl.cell_span(2, 0).unwrap();
        assert_eq!(&md[r2c0.content.clone()], "");
        assert_eq!(r2c0.content.start, r2c0.slot.start + 1);
        let r2c1 = tbl.cell_span(2, 1).unwrap();
        assert_eq!(&md[r2c1.content.clone()], " ");
        let r2c2 = tbl.cell_span(2, 2).unwrap();
        assert_eq!(&md[r2c2.content.clone()], "");
        assert_eq!(r2c2.content.start, r2c2.slot.start + 1);

        // `||x|`
        let r3c0 = tbl.cell_span(3, 0).unwrap();
        assert_eq!(&md[r3c0.content.clone()], "");
        assert_eq!(r3c0.content.start, r3c0.slot.start);
        let r3c1 = tbl.cell_span(3, 1).unwrap();
        assert_eq!(&md[r3c1.content.clone()], "x");

        // Delimiter row offset returns None
        let delim_off = tbl.lines[1].start + 2;
        assert!(tbl.cell_at_offset(delim_off).is_none());
        assert!(syn.table_cell_at(r1c0.content.start).is_some());
    }
}
