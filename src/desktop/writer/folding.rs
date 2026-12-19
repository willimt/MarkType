//! View-only folds. Node identity keeps a fold attached to the same heading
//! when earlier paragraphs change. No placeholder enters the editor document.
use super::{Changed, Writer};
use crate::rich_editor::model::Node;
use gpui_kit::{Context, Window};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    ops::Range,
};

struct Section {
    heading: Node,
    level: u8,
    blocks: Range<usize>,
    positions: Range<usize>,
}

impl Section {
    fn intersects(&self, from: usize, to: usize) -> bool {
        from < self.positions.end && to >= self.positions.start
    }
}

#[derive(Default)]
pub(in crate::desktop) struct SectionFolds {
    revision: u64,
    sections: Vec<Section>,
    // Disjoint outer ranges for virtualization. Nested folds stay recorded
    // when their parent closes, then reappear as soon as it expands.
    hidden: Vec<Range<usize>>,
}

fn level(node: &Node) -> Option<u8> {
    (node.ty().name() == "heading").then(|| {
        node.attrs()
            .get("level")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1) as u8
    })
}

fn foldable(doc: &Node, index: usize) -> bool {
    index + 1 < doc.child_count()
        && level(doc.child(index))
            .is_some_and(|h| level(doc.child(index + 1)).is_none_or(|next| next > h))
}

impl SectionFolds {
    pub(super) fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    pub(super) fn refresh(&mut self, doc: &Node, revision: u64) {
        if !self.sections.is_empty() && self.revision != revision {
            self.rebuild(doc, revision, None);
        }
    }

    fn rebuild(&mut self, doc: &Node, revision: u64, add: Option<usize>) {
        let mut keep: HashSet<_> = self.sections.iter().map(|s| s.heading.as_ptr()).collect();
        self.build_where(doc, revision, |i, child, _| {
            Some(i) == add || keep.remove(&child.as_ptr())
        });
    }

    fn build_where(
        &mut self,
        doc: &Node,
        revision: u64,
        mut should_fold: impl FnMut(usize, &Node, u8) -> bool,
    ) {
        self.revision = revision;
        let mut closed: Vec<Section> = Vec::new();
        let mut pending: Vec<usize> = Vec::new();
        let mut pos = 0;
        for i in 0..doc.child_count() {
            let child = doc.child(i);
            if let Some(h) = level(child) {
                while let Some(&p) = pending.last() {
                    if closed[p].level < h {
                        break;
                    }
                    closed[p].blocks.end = i;
                    closed[p].positions.end = pos;
                    pending.pop();
                }
                if should_fold(i, child, h) && foldable(doc, i) {
                    pending.push(closed.len());
                    closed.push(Section {
                        heading: child.clone(),
                        level: h,
                        blocks: i + 1..doc.child_count(),
                        positions: pos + child.node_size()..doc.content().size(),
                    });
                }
            }
            pos += child.node_size();
        }
        self.sections = closed;
        self.update_hidden();
    }

    pub(in crate::desktop) fn hidden_block_count(&self, heading_block_index: usize) -> usize {
        self.sections
            .iter()
            .find(|s| s.blocks.start == heading_block_index + 1)
            .map_or(0, |s| s.blocks.len())
    }

    pub(super) fn fold_all(&mut self, doc: &Node, revision: u64) {
        self.build_where(doc, revision, |_, _, _| true);
    }

    pub(super) fn unfold_all(&mut self) {
        self.sections.clear();
        self.hidden.clear();
    }

    pub(super) fn snapshot_keys(&self, doc: &Node) -> Vec<(u8, String, usize)> {
        if self.sections.is_empty() {
            return Vec::new();
        }
        let folded_ptrs: HashSet<_> = self.sections.iter().map(|s| s.heading.as_ptr()).collect();
        let mut seen: HashMap<(u8, String), usize> = HashMap::new();
        let mut keys = Vec::with_capacity(self.sections.len());
        for i in 0..doc.child_count() {
            let child = doc.child(i);
            if let Some(h) = level(child) {
                let text = child.text_content();
                let occ = seen.entry((h, text.clone())).or_default();
                let idx = *occ;
                *occ += 1;
                if folded_ptrs.contains(&child.as_ptr()) {
                    keys.push((h, text, idx));
                }
            }
        }
        keys
    }

    pub(super) fn restore_keys(&mut self, doc: &Node, revision: u64, keys: &[(u8, String, usize)]) {
        if keys.is_empty() {
            return;
        }
        let wanted: HashSet<(u8, String, usize)> = keys.iter().cloned().collect();
        let mut seen: HashMap<(u8, String), usize> = HashMap::new();
        self.build_where(doc, revision, |_, child, h| {
            let text = child.text_content();
            let occ = seen.entry((h, text.clone())).or_default();
            let idx = *occ;
            *occ += 1;
            wanted.contains(&(h, text, idx))
        });
    }

    fn update_hidden(&mut self) {
        self.hidden.clear();
        for section in &self.sections {
            if self
                .hidden
                .last()
                .is_none_or(|last| last.end <= section.blocks.start)
            {
                self.hidden.push(section.blocks.clone());
            }
        }
    }

    pub(in crate::desktop) fn hidden(&self, index: usize) -> bool {
        let n = self.hidden.partition_point(|r| r.end <= index);
        self.hidden.get(n).is_some_and(|r| r.contains(&index))
    }

    pub(in crate::desktop) fn heights<'a>(&self, heights: &'a [f32]) -> Cow<'a, [f32]> {
        if self.hidden.is_empty() {
            return Cow::Borrowed(heights);
        }
        // Keep measured heights intact. Expanding a chapter restores its exact
        // previous layout without a second pass of estimates or scroll jumps.
        let mut visible = heights.to_vec();
        for range in &self.hidden {
            if let Some(slice) = visible.get_mut(range.clone()) {
                slice.fill(0.0);
            }
        }
        Cow::Owned(visible)
    }

    pub(super) fn reveal(&mut self, from: usize, to: usize) -> bool {
        self.expand_where(|section| section.intersects(from, to))
    }

    fn expand_where(&mut self, mut predicate: impl FnMut(&Section) -> bool) -> bool {
        let before = self.sections.len();
        self.sections.retain(|s| !predicate(s));
        if self.sections.len() == before {
            return false;
        }
        self.update_hidden();
        true
    }

    fn guard(&mut self, from: usize, to: usize, forward: Option<bool>) -> bool {
        self.expand_where(|s| {
            if s.intersects(from, to) {
                return true;
            }
            if from != to {
                return false;
            }
            match forward {
                Some(true) => to + 1 == s.positions.start,
                Some(false) => from == s.positions.end + 1,
                None => (s.positions.start.saturating_sub(s.heading.node_size())
                    ..s.positions.start)
                    .contains(&from),
            }
        })
    }
}

impl Writer {
    pub(in crate::desktop) fn heading_fold_state(&self, index: usize) -> Option<bool> {
        foldable(self.prose.doc(), index).then(|| self.folds.hidden(index + 1))
    }

    pub(in crate::desktop) fn toggle_heading_fold(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.uses_prose_canvas() || self.prose.preedit().is_some() || self.block_drag.is_some()
        {
            return;
        }
        let doc = self.prose.doc();
        if !foldable(doc, index) {
            return;
        }
        self.folds.refresh(doc, self.prose.revision());
        if !self.folds.expand_where(|s| s.blocks.start == index + 1) {
            self.folds.rebuild(doc, self.prose.revision(), Some(index));
            let selection = self.prose.selection();
            if let Some(fold) = self
                .folds
                .sections
                .iter()
                .find(|s| s.blocks.start == index + 1)
                && fold.intersects(selection.from(), selection.to())
            {
                let caret = fold.positions.start - 1;
                self.prose.set_text_selection(caret, caret);
                cx.emit(Changed::Selection);
            }
        }
        self.hovered_block = None;
        self.selected_card = None;
        self.block_select_all_armed = false;
        self.scroll_anim = None;
        self.reveal = false;
        self.jump_to_top = false;
        self.slash = None;
        self.prose_overlay_dirty = true;
        self.focus(window, cx);
        cx.notify();
    }

    pub fn fold_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.uses_prose_canvas() || self.prose.preedit().is_some() || self.block_drag.is_some()
        {
            return;
        }
        self.folds.fold_all(self.prose.doc(), self.prose.revision());
        let selection = self.prose.selection();
        if let Some(fold) = self
            .folds
            .sections
            .iter()
            .find(|s| s.intersects(selection.from(), selection.to()))
        {
            let caret = fold.positions.start.saturating_sub(1);
            self.prose.set_text_selection(caret, caret);
            cx.emit(Changed::Selection);
        }
        self.hovered_block = None;
        self.selected_card = None;
        self.block_select_all_armed = false;
        self.scroll_anim = None;
        self.reveal = false;
        self.jump_to_top = false;
        self.slash = None;
        self.prose_overlay_dirty = true;
        self.focus(window, cx);
        cx.notify();
    }

    pub fn unfold_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.uses_prose_canvas() || self.folds.is_empty() {
            return;
        }
        self.folds.unfold_all();
        self.hovered_block = None;
        self.scroll_anim = None;
        self.prose_overlay_dirty = true;
        self.focus(window, cx);
        cx.notify();
    }

    /// All cursor-producing actions (including search, IME and selection by
    /// dragging) pass through Render before the next canvas is laid out.
    pub(super) fn prepare_folds(&mut self) {
        if self.folds.is_empty() {
            return;
        }
        if !self.uses_prose_canvas() || self.block_drag.is_some() {
            self.folds = SectionFolds::default();
            return;
        }
        self.folds.refresh(self.prose.doc(), self.prose.revision());
        let sel = self.prose.selection();
        if self.folds.reveal(sel.from(), sel.to()) {
            self.scroll_anim = None;
            self.reveal = true;
            self.prose_overlay_dirty = true;
        }
    }

    /// The first destructive keystroke at a hidden boundary is a reveal,
    /// never a merge with / deletion of text the writer cannot see.
    pub(super) fn guard_fold_deletion(
        &mut self,
        forward: Option<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.folds.is_empty() || !self.is_prose_mode() {
            return false;
        }
        self.folds.refresh(self.prose.doc(), self.prose.revision());
        let sel = self.prose.selection();
        if !self.folds.guard(sel.from(), sel.to(), forward) {
            return false;
        }
        self.reveal = true;
        self.scroll_anim = None;
        self.prose_overlay_dirty = true;
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prose_engine::ProseEngine;
    const SAMPLE: &str = "# A\n\nbody\n\n## B\n\nmore\n\n### C\n\nend\n\n# D\n\nlast";

    #[test]
    fn nested_sections_skip_descendants_and_retain_measured_heights() {
        let engine = ProseEngine::from_markdown(SAMPLE);
        let mut folds = SectionFolds::default();
        folds.rebuild(engine.doc(), engine.revision(), Some(2));
        assert_eq!(folds.hidden, vec![3..6]);
        folds.rebuild(engine.doc(), engine.revision(), Some(0));
        assert_eq!(folds.hidden, vec![1..6]);
        let measured = [30., 21., 22., 23., 24., 25., 26., 27.];
        assert_eq!(
            folds.heights(&measured).as_ref(),
            &[30., 0., 0., 0., 0., 0., 26., 27.]
        );
        assert!(!folds.hidden(0) && folds.hidden(1) && !folds.hidden(6));
        let b = engine.headings()[1].0;
        assert!(folds.reveal(b, b));
        assert_eq!(folds.hidden, vec![3..6]);
        let c = engine.headings()[2].0;
        assert!(folds.reveal(c, c));
        assert_eq!(folds.heights(&measured).as_ref(), &measured);
        assert_eq!(engine.snapshot_markdown(), SAMPLE);
    }

    #[test]
    fn delete_and_backspace_on_both_sides_reveal_hidden_content() {
        let engine = ProseEngine::from_markdown(SAMPLE);
        let mut folds = SectionFolds::default();
        let h = engine.headings();
        for (pos, forward) in [
            (engine.textblock_end(h[0].0), Some(true)),
            (h[3].0, Some(false)),
            (h[0].0, None),
        ] {
            folds.rebuild(engine.doc(), engine.revision(), Some(0));
            assert!(folds.guard(pos, pos, forward));
            assert!(folds.is_empty());
        }
        folds.rebuild(engine.doc(), engine.revision(), Some(0));
        assert!(!folds.guard(h[0].0, h[0].0, Some(true)));
        assert!(folds.guard(h[0].0, h[3].0, Some(true)));
        assert!(folds.is_empty());
    }

    #[test]
    fn no_fold_for_empty_section_or_previous_revision_of_replaced_heading() {
        let mut engine = ProseEngine::from_markdown("# A\n\n# B\n\n文稿\n\n# C");
        assert!(!foldable(engine.doc(), 0));
        assert!(!foldable(engine.doc(), 3));
        let mut folds = SectionFolds::default();
        folds.rebuild(engine.doc(), engine.revision(), Some(1));
        assert!(folds.hidden(2));
        engine.replace_markdown("# A\n\n# New\n\nunrelated");
        folds.refresh(engine.doc(), engine.revision());
        assert!(folds.is_empty());
    }

    #[test]
    fn folds_follow_immutable_nodes_after_typing_elsewhere() {
        let mut engine = ProseEngine::from_markdown(SAMPLE);
        let mut folds = SectionFolds::default();
        folds.rebuild(engine.doc(), engine.revision(), Some(2));
        engine.set_text_selection(1, 1);
        engine.insert_text("新增");
        folds.refresh(engine.doc(), engine.revision());
        assert_eq!(folds.hidden, vec![3..6]);
        let c = engine.headings()[2].0;
        assert!(folds.reveal(c, c));
    }

    #[test]
    fn fold_all_unfold_all_count_and_key_round_trip() {
        let engine = ProseEngine::from_markdown(SAMPLE);
        let mut folds = SectionFolds::default();
        folds.fold_all(engine.doc(), engine.revision());
        assert_eq!(folds.hidden_block_count(0), 5);
        assert_eq!(folds.hidden_block_count(2), 3);
        assert_eq!(folds.hidden_block_count(4), 1);
        assert_eq!(folds.hidden_block_count(6), 1);
        assert_eq!(folds.hidden, vec![1..6, 7..8]);

        let keys = folds.snapshot_keys(engine.doc());
        assert_eq!(keys.len(), 4);

        folds.unfold_all();
        assert!(folds.is_empty());
        assert_eq!(folds.hidden_block_count(0), 0);

        let re_parsed = ProseEngine::from_markdown(SAMPLE);
        folds.restore_keys(re_parsed.doc(), re_parsed.revision(), &keys);
        assert_eq!(folds.hidden, vec![1..6, 7..8]);
        assert_eq!(folds.hidden_block_count(0), 5);
    }
}
