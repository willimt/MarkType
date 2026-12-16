//! Dragging an outline heading moves its complete Markdown section. Use source
//! slices instead of reserializing the editor tree so annotations, formatting,
//! blank lines and CRLF remain intact.
use super::*;
use pulldown_cmark::{Event, Parser, Tag};

type Version = (usize, bool, u64);
type Outline = Rc<[(usize, u8, String)]>;

#[derive(Clone)]
pub(super) struct SectionDrag {
    version: Version,
    pub(super) index: usize,
    end: usize,
    headings: Outline,
    pal: Palette,
}

fn section_end<T>(headings: &[(usize, u8, T)], index: usize) -> usize {
    let level = headings[index].1;
    let following = index + 1;
    following
        + headings[following..]
            .iter()
            .take_while(|h| h.1 > level)
            .count()
}

impl SectionDrag {
    pub(super) fn new(version: Version, index: usize, headings: &Outline, pal: Palette) -> Self {
        Self {
            version,
            index,
            end: section_end(headings, index),
            headings: headings.clone(),
            pal,
        }
    }
    pub(super) fn accepts(&self, version: Version, target: usize) -> bool {
        self.version == version
            && target < self.headings.len()
            && !(self.index..self.end).contains(&target)
    }
}

impl Render for SectionDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (_, level, ref title) = self.headings[self.index];
        div()
            .max_w(px(320.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(rgb(self.pal.accent))
            .shadow_md()
            .bg(rgb(self.pal.paper))
            .text_color(rgb(self.pal.ink))
            .text_size(px(13.5))
            .px(px(12.))
            .py(px(7.))
            .truncate()
            .child(format!("H{level} · {title}"))
    }
}

/// Prose positions count UTF-16 editor units, while source-mode outline offsets
/// point at the title itself. Only top-level headings can delimit a section.
fn boundaries(markdown: &str) -> Vec<(usize, u8, &str)> {
    let body = crate::export::typst::frontmatter::strip_frontmatter(markdown);
    let base = markdown.len() - body.len();
    let mut depth: usize = 0;
    let mut headings = Vec::new();
    for (event, range) in
        Parser::new_ext(body, crate::mv_core::markdown::options()).into_offset_iter()
    {
        match event {
            Event::Start(tag) => {
                if depth == 0
                    && let Tag::Heading { level, .. } = tag
                {
                    let line = body[..range.start].rfind('\n').map_or(0, |i| i + 1);
                    headings.push((
                        base + line,
                        level as u8,
                        body[range].trim_end_matches(['\r', '\n']),
                    ));
                }
                depth += 1;
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    headings
}

fn move_section(
    source: &str,
    shown: &[(usize, u8, String)],
    prose: bool,
    from: usize,
    to: usize,
) -> Option<(String, usize)> {
    if from >= shown.len() || to >= shown.len() {
        return None;
    }
    let mut heads = boundaries(source);
    let locate = |i: usize| {
        if prose {
            return (heads.len() == shown.len()
                && heads.iter().zip(shown).all(|(a, b)| a.1 == b.1))
            .then_some(i);
        }
        let (offset, level, _) = shown[i];
        let line = source.get(..offset)?.rfind('\n').map_or(0, |i| i + 1);
        let idx = heads.binary_search_by_key(&line, |h| h.0).ok()?;
        (heads[idx].1 == level).then_some(idx)
    };
    let from_idx = locate(from)?;
    let to_idx = locate(to)?;
    let from_end = section_end(&heads, from_idx);
    if (from_idx..from_end).contains(&to_idx) {
        return None;
    }
    // Up means before the destination. Down means after its complete subtree.
    let (a, b, c, new_index) = if from_idx < to_idx {
        let to_end = section_end(&heads, to_idx);
        let count = section_end(shown, from) - from;
        (
            from_idx,
            from_end,
            to_end,
            section_end(shown, to).checked_sub(count)?,
        )
    } else {
        (to_idx, from_idx, from_end, to)
    };
    let limits = (
        heads[a].0,
        heads[b].0,
        heads.get(c).map_or(source.len(), |h| h.0),
    );
    heads[a..c].rotate_left(b - a);
    let (a, b, c) = limits;
    let left = &source[a..b];
    let right = &source[b..c];
    // Separators stay in place. This also preserves a missing final newline
    // when moving the final chapter into the middle, without joining lines.
    let l = left.trim_end_matches(['\r', '\n']);
    let r = right.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(source.len());
    out.push_str(&source[..a]);
    out.push_str(r);
    out.push_str(&left[l.len()..]);
    out.push_str(l);
    out.push_str(&right[r.len()..]);
    out.push_str(&source[c..]);
    // A fence can swallow a heading. A Setext underline can also absorb the
    // preceding paragraph without changing the number of headings.
    if !boundaries(&out)
        .iter()
        .map(|h| (h.1, h.2))
        .eq(heads.iter().map(|h| (h.1, h.2)))
    {
        return None;
    }
    Some((out, new_index))
}

impl Workbench {
    pub(super) fn reorder_section(
        &mut self,
        item: &SectionDrag,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if !item.accepts(tab.search_version(cx), target) || tab.writer.read(cx).read_only {
            return;
        }
        let source = tab.writer.update(cx, |v, _| v.snapshot_markdown());
        let Some((out, index)) =
            move_section(&source, &item.headings, item.version.1, item.index, target)
        else {
            self.show_toast(
                FeedbackTone::Warning,
                if self.prefs.language.is_english() {
                    "Cannot safely move this section. Check heading boundaries and code fences."
                } else {
                    "无法安全移动这一节，请检查标题层级和代码围栏。"
                },
                cx,
            );
            return;
        };
        if !self.apply_tool_edit(out, window, cx) {
            return;
        }
        self.toc_collapsed.clear();
        if let Some(tab) = self.tabs.get(self.active_tab) {
            tab.writer.update(cx, |writer, cx| {
                if let Some(&(pos, ..)) = writer.cached_headings().get(index) {
                    writer.jump_to_outline_pos(pos, window, cx);
                }
                writer.focus(window, cx);
            });
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reorder(md: &str, from: usize, to: usize) -> Option<(String, usize)> {
        let heads = crate::mv_core::projection::source_headings(md);
        move_section(md, &heads, false, from, to)
    }

    #[test]
    fn moves_whole_subtrees_both_ways_preserving_front_matter_crlf_and_eof() {
        let prefix = "---\r\ntitle: Test\r\n---\r\nIntro\r\n\r\n";
        let first =
            "  # 甲 **粗体**\r\n\r\n## 子节\r\n\r\n[链接](a%20b)\r\n\r\n~~~\r\n# code\r\n~~~";
        let second = "# 乙\r\n\r\n> # 引用\r\n\r\n## 小节\r\n\r\n正文";
        let md = format!("{prefix}{first}\r\n\r\n{second}");
        let expected = format!("{prefix}{second}\r\n\r\n{first}");
        assert_eq!(reorder(&md, 0, 2), Some((expected.clone(), 2)));
        assert_eq!(reorder(&md, 2, 0), Some((expected.clone(), 0)));
        assert_eq!(reorder(&expected, 0, 2), Some((md, 2)));
    }

    #[test]
    fn disallows_own_descendants_and_unclosed_fences() {
        let md = "# One\n## Two\n### Three\n# Four\n~~~\nunfinished";
        assert!(reorder(md, 0, 0).is_none());
        assert!(reorder(md, 0, 2).is_none());
        assert!(reorder(md, 3, 0).is_none());
        assert!(reorder(md, 4, 0).is_none());
    }

    #[test]
    fn refuses_to_absorb_paragraph_into_a_setext_heading() {
        let md = "B\n===\nb\n# A\na\n# C\nc";
        let shown = vec![(1, 1, "B".into()), (9, 1, "A".into()), (19, 1, "C".into())];
        assert!(move_section(md, &shown, true, 0, 1).is_none());
    }

    #[test]
    fn supports_setext_headings_and_keeps_missing_newline_in_prose_mode() {
        let md = "表示\n===\n\nOne\n\n次章\n===\n\nTwo";
        let heads = vec![(1, 1, "表示".into()), (20, 1, "次章".into())];
        let (moved, index) = move_section(md, &heads, true, 0, 1).unwrap();
        assert_eq!(index, 1);
        assert_eq!(moved, "次章\n===\n\nTwo\n\n表示\n===\n\nOne");
        assert!(
            move_section(
                md,
                &[(1, 1, String::new()), (2, 2, String::new())],
                true,
                0,
                1
            )
            .is_none()
        );
    }

    #[test]
    fn reorder_is_a_single_prose_undo_and_redo() {
        let original = "# 甲\n\n## 一\n\n![示例|400](a.png)\n\n## 二\n\ntext\n";
        let mut engine = crate::prose_engine::ProseEngine::from_markdown(original);
        let (changed, _) = move_section(original, &engine.headings(), true, 2, 1).unwrap();
        assert!(engine.replace_markdown(&changed));
        assert_eq!(engine.markdown(), changed);
        assert!(engine.undo());
        assert_eq!(engine.markdown(), original);
        assert!(engine.redo());
        assert_eq!(engine.markdown(), changed);
    }
}
