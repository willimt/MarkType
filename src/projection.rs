//! View projection engine for Route A (Live Preview / Source / Reading).
//!
//! Computes visible text, styled runs, rich block anchors, and exact bidirectional
//! mappings between canonical UTF-8 source bytes and visible display bytes.

use crate::document::{Snapshot, clamp_to_char_boundary};
use crate::markdown::{CalloutKind, Style, Syntax};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    #[default]
    LivePreview,
    Source,
    Reading,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineBlockKind {
    Paragraph,
    Heading(u8),
    Quote {
        quote_index: usize,
        depth: usize,
        callout: Option<CalloutKind>,
    },
    ListItem {
        depth: usize,
        ordered: bool,
        task: Option<(Range<usize>, bool)>,
    },
    CodeLine {
        code_index: usize,
        is_fence_edge: bool,
        language: String,
        is_mermaid: bool,
    },
    TableLine {
        table_index: usize,
        is_first_line: bool,
    },
    DisplayMath {
        math_index: usize,
        is_first_line: bool,
    },
    Image {
        image_index: usize,
    },
    FrontmatterLine {
        is_first_line: bool,
    },
    HorizontalRule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectedLine {
    pub line_index: usize,
    pub source_range: Range<usize>,
    pub visible_range: Range<usize>,
    pub active: bool,
    pub block: LineBlockKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectedSpan {
    pub visible_range: Range<usize>,
    pub style: Style,
    pub is_syntax_marker: bool,
}

#[derive(Clone, Debug)]
struct Segment {
    source: Range<usize>,
    visible: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct Projection {
    pub snapshot: Snapshot,
    pub mode: ViewMode,
    pub syntax: Syntax,
    pub visible_text: String,
    pub lines: Vec<ProjectedLine>,
    pub spans: Vec<ProjectedSpan>,
    segments: Vec<Segment>,
}

fn ranges_overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start <= b.end && b.start <= a.end
}

fn line_overlaps_selection(line: &Range<usize>, sel: &Range<usize>) -> bool {
    if sel.start == sel.end {
        line.start <= sel.start && sel.start <= line.end
    } else {
        line.start <= sel.end && sel.start <= line.end
    }
}

fn push_hidden_span(hidden: &mut Vec<Range<usize>>, r: Range<usize>) {
    if r.start < r.end {
        hidden.push(r);
    }
}

fn quote_prefix_end(source: &str, line: &Range<usize>, max_depth: usize) -> usize {
    let bytes = source.as_bytes();
    let mut cur = line.start;
    let limit = line.end.min(bytes.len());
    for _ in 0..max_depth.max(1) {
        let mut ws = cur;
        for _ in 0..3 {
            if ws < limit && bytes[ws] == b' ' {
                ws += 1;
            } else {
                break;
            }
        }
        if ws < limit && bytes[ws] == b'>' {
            cur = ws + 1;
            if cur < limit && (bytes[cur] == b' ' || bytes[cur] == b'\t') {
                cur += 1;
            }
        } else {
            break;
        }
    }
    cur.min(limit)
}

fn task_prefix_end(source: &str, line_end: usize, cb_range: &Range<usize>) -> usize {
    let bytes = source.as_bytes();
    let limit = line_end.min(bytes.len());
    let mut cur = cb_range.end.min(limit);
    if cur < limit && (bytes[cur] == b' ' || bytes[cur] == b'\t') {
        cur += 1;
    }
    cur
}

fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = merged.last_mut().filter(|l| l.end >= r.start) {
            last.end = last.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    merged
}

impl Projection {
    pub fn build(snapshot: Snapshot, mode: ViewMode, caret_range: Range<usize>) -> Self {
        let source = snapshot.source.as_ref();
        let syntax = Syntax::parse(source);

        let mut raw_lines: Vec<Range<usize>> = Vec::new();
        let mut pos = 0usize;
        for part in source.split('\n') {
            let end = pos + part.len();
            raw_lines.push(pos..end);
            pos = end + 1;
        }
        if raw_lines.is_empty() {
            raw_lines.push(0..0);
        }

        let mut hidden_ranges: Vec<Range<usize>> = Vec::new();
        let mut active_lines = vec![false; raw_lines.len()];
        let mut pad_starts: HashMap<usize, (usize, usize)> = HashMap::new(); // body.start -> (inline_idx, full.start)
        let mut pad_ends: BTreeMap<usize, (usize, usize)> = BTreeMap::new(); // body.end -> (inline_idx, full.end)

        if mode != ViewMode::Source {
            for (idx, lr) in raw_lines.iter().enumerate() {
                if mode == ViewMode::LivePreview && line_overlaps_selection(lr, &caret_range) {
                    active_lines[idx] = true;
                }
            }
        }

        if mode != ViewMode::Source {
            // Headings: hide `# ` prefix on inactive lines
            for h in &syntax.headings {
                let line_active =
                    mode == ViewMode::LivePreview && line_overlaps_selection(&h.full, &caret_range);
                if !line_active {
                    push_hidden_span(&mut hidden_ranges, h.marker.clone());
                }
            }

            // Inline delimiters: hide prefix/suffix markers when line isn't active
            for (inline_idx, span) in syntax.inlines.iter().enumerate() {
                let span_active = mode == ViewMode::LivePreview
                    && raw_lines
                        .iter()
                        .enumerate()
                        .any(|(idx, lr)| active_lines[idx] && ranges_overlap(lr, &span.full));
                if !span_active {
                    if span.style.link.is_some() {
                        // `[body](url)`: hide `[` and `](url)`
                        push_hidden_span(&mut hidden_ranges, span.full.start..span.body.start);
                        push_hidden_span(&mut hidden_ranges, span.body.end..span.full.end);
                    } else {
                        push_hidden_span(&mut hidden_ranges, span.full.start..span.body.start);
                        push_hidden_span(&mut hidden_ranges, span.body.end..span.full.end);
                        if span.style.code
                            && span.full.start < span.body.start
                            && span.body.start < span.body.end
                            && span.body.end < span.full.end
                        {
                            pad_starts.insert(span.body.start, (inline_idx, span.full.start));
                            pad_ends.insert(span.body.end, (inline_idx, span.full.end));
                        }
                    }
                }
            }

            // Code fence opening/closing lines: hide when caret is not on that specific fence line
            for code in &syntax.codes {
                if code.is_fenced {
                    let open_active = mode == ViewMode::LivePreview
                        && line_overlaps_selection(&code.opening, &caret_range);
                    if !open_active && !code.body.is_empty() {
                        // Hide opening line up to its trailing newline so the code body remains aligned
                        let open_end = (code.opening.end + 1).min(source.len());
                        push_hidden_span(&mut hidden_ranges, code.opening.start..open_end);
                    }
                    let close_active = mode == ViewMode::LivePreview
                        && line_overlaps_selection(&code.closing, &caret_range);
                    if !close_active
                        && code.closing.start > code.opening.start
                        && !code.body.is_empty()
                    {
                        push_hidden_span(&mut hidden_ranges, code.closing.clone());
                    }
                }
            }

            // Blockquotes & callouts: hide leading `> ` prefix on inactive lines
            for (idx, lr) in raw_lines.iter().enumerate() {
                if !active_lines[idx]
                    && let Some(q) = syntax
                        .quotes
                        .iter()
                        .rev()
                        .find(|q| lr.start >= q.full.start && lr.start < q.full.end)
                {
                    let prefix_end = quote_prefix_end(source, lr, q.depth);
                    push_hidden_span(&mut hidden_ranges, lr.start..prefix_end);
                }
            }

            // Lists & task items: hide `- [x] ` / `- ` markers (or leading indent for ordered lists) on inactive lines
            for item in &syntax.list_items {
                if let Ok(idx) = raw_lines.binary_search_by_key(&item.line_start, |lr| lr.start)
                    && !active_lines[idx]
                {
                    let lr = &raw_lines[idx];
                    if let Some((cb_range, _)) = &item.task {
                        let prefix_end = task_prefix_end(source, lr.end, cb_range);
                        push_hidden_span(&mut hidden_ranges, item.line_start..prefix_end);
                    } else if !item.ordered {
                        push_hidden_span(
                            &mut hidden_ranges,
                            item.line_start..item.marker_range.end,
                        );
                    } else {
                        let indent = source[item.marker_range.clone()]
                            .bytes()
                            .take_while(|&b| b == b' ' || b == b'\t')
                            .count();
                        push_hidden_span(
                            &mut hidden_ranges,
                            item.line_start..(item.line_start + indent),
                        );
                    }
                }
            }
        }

        let merged_hidden = merge_ranges(hidden_ranges);

        let mut visible_text = String::with_capacity(source.len());
        let mut segments = Vec::new();
        let mut lines = Vec::with_capacity(raw_lines.len());
        let mut padded_vis_starts: HashMap<usize, usize> = HashMap::new();
        let mut padded_vis_ends: HashMap<usize, usize> = HashMap::new();

        let mut hidden_idx = 0usize;
        for (line_index, lr) in raw_lines.iter().enumerate() {
            let vis_line_start = visible_text.len();
            let mut cur = lr.start;

            while cur < lr.end {
                while hidden_idx < merged_hidden.len() && merged_hidden[hidden_idx].end <= cur {
                    hidden_idx += 1;
                }
                if hidden_idx < merged_hidden.len() && merged_hidden[hidden_idx].start <= cur {
                    let skip_to = merged_hidden[hidden_idx].end.min(lr.end);
                    cur = skip_to;
                    continue;
                }
                if let Some((inline_idx, full_start)) = pad_starts.remove(&cur) {
                    let pad_vis_start = visible_text.len();
                    visible_text.push('\u{00A0}');
                    let pad_vis_end = visible_text.len();
                    segments.push(Segment {
                        source: full_start..full_start,
                        visible: pad_vis_start..pad_vis_end,
                    });
                    padded_vis_starts.insert(inline_idx, pad_vis_start);
                }
                let next_hidden = merged_hidden
                    .get(hidden_idx)
                    .map_or(lr.end, |h| h.start.min(lr.end));
                let next_pad_end = pad_ends
                    .range((cur + 1)..)
                    .next()
                    .map_or(lr.end, |(&k, _)| k.min(lr.end));
                let stop = next_hidden.min(next_pad_end);
                if cur < stop {
                    let vis_start = visible_text.len();
                    visible_text.push_str(&source[cur..stop]);
                    let vis_end = visible_text.len();
                    segments.push(Segment {
                        source: cur..stop,
                        visible: vis_start..vis_end,
                    });
                    cur = stop;
                    if let Some((inline_idx, full_end)) = pad_ends.remove(&cur) {
                        let pad_vis_start = visible_text.len();
                        visible_text.push('\u{00A0}');
                        let pad_vis_end = visible_text.len();
                        segments.push(Segment {
                            source: full_end..full_end,
                            visible: pad_vis_start..pad_vis_end,
                        });
                        padded_vis_ends.insert(inline_idx, pad_vis_end);
                    }
                }
            }

            let vis_line_end = visible_text.len();
            if line_index + 1 < raw_lines.len() {
                let nl_src = lr.end;
                let nl_vis = visible_text.len();
                visible_text.push('\n');
                segments.push(Segment {
                    source: nl_src..(nl_src + 1),
                    visible: nl_vis..(nl_vis + 1),
                });
            }

            let block = classify_line(&syntax, lr, line_index, &raw_lines);
            lines.push(ProjectedLine {
                line_index,
                source_range: lr.clone(),
                visible_range: vis_line_start..vis_line_end,
                active: active_lines[line_index],
                block,
            });
        }

        let padded_code_ranges: HashMap<usize, Range<usize>> = padded_vis_starts
            .into_iter()
            .filter_map(|(idx, s)| padded_vis_ends.get(&idx).map(|&e| (idx, s..e)))
            .collect();

        let spans = build_spans(
            &syntax,
            source,
            mode,
            &lines,
            &padded_code_ranges,
            &|src_off| map_source_to_visible(&segments, visible_text.len(), src_off),
        );

        Self {
            snapshot,
            mode,
            syntax,
            visible_text,
            lines,
            spans,
            segments,
        }
    }

    /// Map a canonical UTF-8 source byte offset to a visible UTF-8 byte offset.
    pub fn source_to_visible(&self, source_byte: usize) -> usize {
        let clamped = clamp_to_char_boundary(self.snapshot.source.as_ref(), source_byte);
        let mapped = map_source_to_visible(&self.segments, self.visible_text.len(), clamped);
        clamp_to_char_boundary(&self.visible_text, mapped)
    }

    /// Map a visible UTF-8 byte offset back to a canonical UTF-8 source byte offset.
    pub fn visible_to_source(&self, visible_byte: usize) -> usize {
        let clamped = clamp_to_char_boundary(&self.visible_text, visible_byte);
        let mapped = map_visible_to_source(&self.segments, self.snapshot.source.len(), clamped);
        clamp_to_char_boundary(self.snapshot.source.as_ref(), mapped)
    }

    pub fn line_at_source(&self, source_byte: usize) -> Option<&ProjectedLine> {
        let idx = self
            .lines
            .partition_point(|l| l.source_range.end < source_byte);
        self.lines.get(idx.min(self.lines.len().saturating_sub(1)))
    }
}

fn classify_line(
    syntax: &Syntax,
    lr: &Range<usize>,
    line_index: usize,
    _raw_lines: &[Range<usize>],
) -> LineBlockKind {
    if let Some(fm) = &syntax.frontmatter
        && lr.start >= fm.full.start
        && lr.end <= fm.full.end
    {
        return LineBlockKind::FrontmatterLine {
            is_first_line: line_index == 0 || lr.start == fm.full.start,
        };
    }
    if let Some((idx, code)) = syntax
        .codes
        .iter()
        .enumerate()
        .find(|(_, c)| lr.start >= c.full.start && lr.start < c.full.end)
    {
        let is_fence_edge = (lr.start == code.opening.start && code.is_fenced)
            || (code.closing.start > code.opening.start && lr.start == code.closing.start);
        return LineBlockKind::CodeLine {
            code_index: idx,
            is_fence_edge,
            language: code.language.clone(),
            is_mermaid: code.is_mermaid,
        };
    }
    if let Some((idx, table)) = syntax
        .tables
        .iter()
        .enumerate()
        .find(|(_, t)| lr.start >= t.full.start && lr.start < t.full.end)
    {
        return LineBlockKind::TableLine {
            table_index: idx,
            is_first_line: table.lines.first().is_some_and(|f| f.start == lr.start),
        };
    }
    if let Some((idx, dm)) = syntax
        .display_maths
        .iter()
        .enumerate()
        .find(|(_, m)| lr.start >= m.full.start && lr.start < m.full.end)
    {
        return LineBlockKind::DisplayMath {
            math_index: idx,
            is_first_line: lr.start <= dm.full.start,
        };
    }
    if let Some((idx, _)) = syntax
        .images
        .iter()
        .enumerate()
        .find(|(_, img)| img.standalone && lr.start <= img.full.start && img.full.end <= lr.end)
    {
        return LineBlockKind::Image { image_index: idx };
    }
    if syntax.hrs.iter().any(|hr| hr.start == lr.start) {
        return LineBlockKind::HorizontalRule;
    }
    if let Some(h) = syntax.heading_on_line(lr.start) {
        return LineBlockKind::Heading(h.level);
    }
    if let Some(item) = syntax
        .list_items
        .iter()
        .find(|it| it.line_start == lr.start)
    {
        return LineBlockKind::ListItem {
            depth: item.depth,
            ordered: item.ordered,
            task: item.task.clone(),
        };
    }
    if let Some((q_idx, q)) = syntax
        .quotes
        .iter()
        .enumerate()
        .rev()
        .find(|(_, q)| lr.start >= q.full.start && lr.start < q.full.end)
    {
        return LineBlockKind::Quote {
            quote_index: q_idx,
            depth: q.depth,
            callout: q.callout,
        };
    }
    LineBlockKind::Paragraph
}

fn build_spans(
    syntax: &Syntax,
    source: &str,
    mode: ViewMode,
    lines: &[ProjectedLine],
    padded_code_ranges: &HashMap<usize, Range<usize>>,
    map_src: &dyn Fn(usize) -> usize,
) -> Vec<ProjectedSpan> {
    let mut spans = Vec::new();
    for h in &syntax.headings {
        let m_start = map_src(h.marker.start);
        let m_end = map_src(h.marker.end);
        if m_start < m_end {
            spans.push(ProjectedSpan {
                visible_range: m_start..m_end,
                style: Style::default(),
                is_syntax_marker: true,
            });
        }
        let b_start = map_src(h.body.start);
        let b_end = map_src(h.body.end);
        if b_start < b_end {
            spans.push(ProjectedSpan {
                visible_range: b_start..b_end,
                style: Style {
                    bold: true,
                    ..Style::default()
                },
                is_syntax_marker: false,
            });
        }
    }

    for item in &syntax.list_items {
        let marker_end = if let Some((cb_range, _)) = &item.task {
            task_prefix_end(source, item.full.end.min(source.len()), cb_range)
        } else {
            item.marker_range.end
        };
        let m_start = map_src(item.marker_range.start);
        let m_end = map_src(marker_end);
        if m_start < m_end {
            spans.push(ProjectedSpan {
                visible_range: m_start..m_end,
                style: Style::default(),
                is_syntax_marker: true,
            });
        }
    }

    for line in lines {
        if let LineBlockKind::Quote { depth, .. } = line.block {
            let p_end = quote_prefix_end(source, &line.source_range, depth);
            let m_start = map_src(line.source_range.start);
            let m_end = map_src(p_end);
            if m_start < m_end {
                spans.push(ProjectedSpan {
                    visible_range: m_start..m_end,
                    style: Style::default(),
                    is_syntax_marker: true,
                });
            }
        }
    }

    for (inline_idx, inline) in syntax.inlines.iter().enumerate() {
        let body_start = map_src(inline.body.start);
        let body_end = map_src(inline.body.end);
        let span_range = padded_code_ranges
            .get(&inline_idx)
            .cloned()
            .unwrap_or(body_start..body_end);
        if span_range.start < span_range.end {
            spans.push(ProjectedSpan {
                visible_range: span_range,
                style: inline.style.clone(),
                is_syntax_marker: false,
            });
        }
        if mode != ViewMode::Reading {
            let full_start = map_src(inline.full.start);
            let full_end = map_src(inline.full.end);
            if full_start < body_start {
                spans.push(ProjectedSpan {
                    visible_range: full_start..body_start,
                    style: Style::default(),
                    is_syntax_marker: true,
                });
            }
            if body_end < full_end {
                spans.push(ProjectedSpan {
                    visible_range: body_end..full_end,
                    style: Style::default(),
                    is_syntax_marker: true,
                });
            }
        }
    }

    // Mark active fence edge lines as syntax markers in Source / LivePreview
    for line in lines {
        if matches!(
            line.block,
            LineBlockKind::CodeLine {
                is_fence_edge: true,
                ..
            }
        ) && !line.visible_range.is_empty()
        {
            spans.push(ProjectedSpan {
                visible_range: line.visible_range.clone(),
                style: Style {
                    code: true,
                    ..Style::default()
                },
                is_syntax_marker: true,
            });
        }
    }

    spans.sort_by_key(|s| (s.visible_range.start, s.visible_range.end));
    spans
}

fn map_source_to_visible(segments: &[Segment], visible_len: usize, source_byte: usize) -> usize {
    if segments.is_empty() {
        return 0;
    }
    let idx = segments.partition_point(|seg| seg.source.end <= source_byte);
    if let Some(seg) = segments.get(idx) {
        if source_byte <= seg.source.start {
            seg.visible.start
        } else {
            let delta = (source_byte - seg.source.start).min(seg.visible.len());
            seg.visible.start + delta
        }
    } else {
        visible_len
    }
}

fn map_visible_to_source(segments: &[Segment], source_len: usize, visible_byte: usize) -> usize {
    if segments.is_empty() {
        return 0;
    }
    let idx = segments.partition_point(|seg| seg.visible.end <= visible_byte);
    if let Some(seg) = segments.get(idx) {
        if visible_byte <= seg.visible.start {
            seg.source.start
        } else {
            let delta = (visible_byte - seg.visible.start).min(seg.source.len());
            seg.source.start + delta
        }
    } else {
        source_len
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    #[test]
    fn live_preview_expands_active_line_and_hides_inactive_markers() {
        let md = "# 标题\n\n这是 **加粗** 文本";
        let doc = Document::new(md);
        // Caret on line 0 (`# 标题`)
        let proj = Projection::build(doc.snapshot(), ViewMode::LivePreview, 2..2);
        assert!(proj.lines[0].active);
        assert!(!proj.lines[2].active);
        assert!(proj.visible_text.starts_with("# 标题"));
        // Line 2 is inactive so `**` is hidden
        assert!(proj.visible_text.ends_with("这是 加粗 文本"));

        // Move caret onto line 2 -> `**` expands, `# ` hides
        let line2_pos = md.find("加粗").unwrap();
        let proj2 = Projection::build(doc.snapshot(), ViewMode::LivePreview, line2_pos..line2_pos);
        assert!(!proj2.lines[0].active);
        assert!(proj2.lines[2].active);
        assert!(proj2.visible_text.starts_with("标题"));
        assert!(proj2.visible_text.ends_with("这是 **加粗** 文本"));
    }

    #[test]
    fn roundtrip_mapping_stays_within_utf8_boundaries() {
        let md = "# 第一章\n\n中文 **加粗内容** 和 [链接](https://rust-lang.org) 结尾";
        let doc = Document::new(md);
        let proj = Projection::build(doc.snapshot(), ViewMode::LivePreview, 0..0);
        for v_idx in 0..=proj.visible_text.len() {
            if proj.visible_text.is_char_boundary(v_idx) {
                let src = proj.visible_to_source(v_idx);
                assert!(md.is_char_boundary(src));
            }
        }
        for s_idx in 0..=md.len() {
            if md.is_char_boundary(s_idx) {
                let vis = proj.source_to_visible(s_idx);
                assert!(proj.visible_text.is_char_boundary(vis));
            }
        }
    }

    #[test]
    fn source_mode_preserves_every_character_losslessly() {
        let md = "# 标题\n\n- [x] 项目\n**粗体**";
        let doc = Document::new(md);
        let proj = Projection::build(doc.snapshot(), ViewMode::Source, 0..0);
        assert_eq!(proj.visible_text, md);
    }

    #[test]
    fn inactive_quotes_tasks_and_lists_hide_markers_and_expand_on_caret() {
        let md = "# 标题\n\n> [!TIP]\n> 第一行内容\n\n- [x] 完成任务\n- 无序项\n1. 有序项";
        let doc = Document::new(md);
        // Caret at line 0 (`# 标题`)
        let proj = Projection::build(doc.snapshot(), ViewMode::LivePreview, 0..0);
        let quote_line = &proj.visible_text[proj.lines[3].visible_range.clone()];
        assert_eq!(quote_line, "第一行内容");
        let task_line = &proj.visible_text[proj.lines[5].visible_range.clone()];
        assert_eq!(task_line, "完成任务");
        let ul_line = &proj.visible_text[proj.lines[6].visible_range.clone()];
        assert_eq!(ul_line, "无序项");
        let ol_line = &proj.visible_text[proj.lines[7].visible_range.clone()];
        assert_eq!(ol_line, "1. 有序项");

        // Move caret onto quote body line -> `> ` expands back
        let q_pos = md.find("第一行内容").unwrap();
        let proj_q = Projection::build(doc.snapshot(), ViewMode::LivePreview, q_pos..q_pos);
        assert_eq!(
            &proj_q.visible_text[proj_q.lines[3].visible_range.clone()],
            "> 第一行内容"
        );
        // Move caret onto task line -> `- [x] ` expands back
        let t_pos = md.find("完成任务").unwrap();
        let proj_t = Projection::build(doc.snapshot(), ViewMode::LivePreview, t_pos..t_pos);
        assert_eq!(
            &proj_t.visible_text[proj_t.lines[5].visible_range.clone()],
            "- [x] 完成任务"
        );
    }

    #[test]
    fn inactive_inline_code_adds_nbsp_padding_and_preserves_roundtrip_mapping() {
        let md = "标题\n\n输入 `*`、`~` 与 `Ctrl+Shift+P` 导出。";
        let doc = Document::new(md);
        // Inactive paragraph (caret on line 0)
        let proj = Projection::build(doc.snapshot(), ViewMode::LivePreview, 0..0);
        let line_vis = &proj.visible_text[proj.lines[2].visible_range.clone()];
        assert_eq!(
            line_vis,
            "输入 \u{00A0}*\u{00A0}、\u{00A0}~\u{00A0} 与 \u{00A0}Ctrl+Shift+P\u{00A0} 导出。"
        );
        let code_spans: Vec<&ProjectedSpan> = proj
            .spans
            .iter()
            .filter(|s| s.style.code && !s.is_syntax_marker)
            .collect();
        assert_eq!(code_spans.len(), 3);
        assert_eq!(
            &proj.visible_text[code_spans[0].visible_range.clone()],
            "\u{00A0}*\u{00A0}"
        );
        assert_eq!(
            &proj.visible_text[code_spans[2].visible_range.clone()],
            "\u{00A0}Ctrl+Shift+P\u{00A0}"
        );
        for v in 0..=proj.visible_text.len() {
            if proj.visible_text.is_char_boundary(v) {
                assert!(md.is_char_boundary(proj.visible_to_source(v)));
            }
        }
        for s in 0..=md.len() {
            if md.is_char_boundary(s) {
                assert!(
                    proj.visible_text
                        .is_char_boundary(proj.source_to_visible(s))
                );
            }
        }

        // Caret enters paragraph -> expands raw backticks without NBSP
        let p_pos = md.find("导出").unwrap();
        let proj_active = Projection::build(doc.snapshot(), ViewMode::LivePreview, p_pos..p_pos);
        assert_eq!(
            &proj_active.visible_text[proj_active.lines[2].visible_range.clone()],
            "输入 `*`、`~` 与 `Ctrl+Shift+P` 导出。"
        );

        // Source mode stays lossless
        let proj_src = Projection::build(doc.snapshot(), ViewMode::Source, 0..0);
        assert_eq!(proj_src.visible_text, md);
    }
}
