//! Image drops preserve the selection's text. Clipboard pastes use the editor's
//! normal insertion point and never add block padding in source mode.

use super::{Editor, Selection, Writer};
use crate::mv_core::document::InsertionAnchor;
use crate::prose_engine::ProseEngine;
use crate::rich_editor::{
    extensions::{history::close_history, starter},
    formats::MarkdownFormat,
    model::{Attrs, Fragment, Node, Schema},
    state::{Selection as ProseSelection, TransactionOrigin},
};
use gpui_kit::{Context, Window};

/// An upload is not an edit until it succeeds. Never put temporary URLs in
/// Markdown, undo history, recovery journals or files being exported.
#[derive(Clone, PartialEq)]
pub(in crate::desktop) enum UploadAnchor {
    Source(InsertionAnchor),
    Visual(Node),
}

fn image_blocks(schema: &Schema, images: &[(String, String)]) -> Option<Vec<Node>> {
    let mut blocks = Vec::with_capacity(images.len());
    for (alt, url) in images {
        if url.trim().is_empty() || url.contains(['\0', '\r', '\n']) || alt.contains('\0') {
            return None;
        }
        let mut attrs = Attrs::new();
        attrs.insert("src".into(), url.as_str().into());
        attrs.insert("alt".into(), alt.as_str().into());
        let image = schema
            .node("image", Some(attrs), Fragment::empty(), vec![])
            .ok()?;
        blocks.push(
            schema
                .node("paragraph", None, Fragment::from(image), vec![])
                .ok()?,
        );
    }
    (!blocks.is_empty()).then_some(blocks)
}

fn insert_visual(prose: &mut ProseEngine, images: &[(String, String)]) -> bool {
    let Some(mut blocks) = image_blocks(prose.schema(), images) else {
        return false;
    };
    let Ok(trailing) = prose
        .schema()
        .node("paragraph", None, Fragment::empty(), vec![])
    else {
        return false;
    };
    blocks.push(trailing);
    let fragment = Fragment::from(blocks);
    let end = prose.selection().resolved_to();
    // Replace only a vacant top-level paragraph. For a node selection or
    // Select All, the end is already a boundary between top-level blocks.
    let (from, to) = if end.depth == 0 {
        (prose.selection().to(), prose.selection().to())
    } else if end.depth == 1
        && end.parent().ty().name() == "paragraph"
        && end.parent().content().size() == 0
    {
        (end.before(1), end.after(1))
    } else {
        (end.after(1), end.after(1))
    };
    let caret = from + fragment.size() - 1;
    let mut tr = prose.state().tr();
    close_history(&mut tr);
    tr.set_origin(TransactionOrigin::Paste);
    if tr.replace_with(from, to, fragment).is_err() || !tr.doc_changed() {
        return false;
    }
    let Ok(pos) = tr.doc().resolve(caret) else {
        return false;
    };
    tr.set_selection(ProseSelection::near(&pos, 1));
    if !prose.apply(tr) {
        return false;
    }
    prose.close_history();
    true
}

fn insert_source(editor: &mut Editor, markdown: &str) -> bool {
    if markdown.is_empty() {
        return false;
    }
    let source = editor.document.source();
    let selection = editor.document.selection().range();
    // Keep the entire line intact, including when the selection runs backwards.
    let mut at = if !selection.is_empty() && source[..selection.end].ends_with('\n') {
        selection.end - 1
    } else {
        source[selection.end..]
            .find('\n')
            .map_or(source.len(), |n| selection.end + n)
    };
    if source[..at].ends_with('\r') {
        at -= 1;
    }
    insert_source_at(editor, markdown, at, false, false)
}

fn insert_source_at(
    editor: &mut Editor,
    markdown: &str,
    at: usize,
    inline: bool,
    keep_selection: bool,
) -> bool {
    if markdown.is_empty() || editor.marked_range().is_some() {
        return false;
    }
    let source = editor.document.source();
    let (before, after) = source.split_at(at);
    let eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let gap = eol.repeat(2);
    let mut text = String::new();
    if !inline && !before.is_empty() && !before.ends_with(&gap) {
        if !before.ends_with('\n') {
            text.push_str(eol);
        }
        text.push_str(eol);
    }
    text.push_str(&markdown.replace('\n', eol));
    let mut caret = Selection::caret(at + text.len());
    if !inline {
        if !after.is_empty() && !after.starts_with(eol) {
            text.push_str(eol);
        }
        if (!after.is_empty() && after != eol && !after.starts_with(&gap))
            || (after.is_empty() && source.ends_with('\n'))
        {
            text.push_str(eol);
        }
    }
    if keep_selection {
        let current = editor.document.selection();
        let shift = |pos| if pos < at { pos } else { pos + text.len() };
        caret = Selection {
            anchor: shift(current.anchor),
            head: shift(current.head),
        };
    }
    // A zero-width replace keeps the original selection in the undo record.
    if !matches!(
        editor.document.replace_and_select(at..at, &text, caret),
        Ok(true)
    ) {
        return false;
    }
    editor.reproject();
    true
}

fn insert_visual_at(prose: &mut ProseEngine, block: &Node, images: &[(String, String)]) -> bool {
    if prose.preedit().is_some() {
        return false;
    }
    // Immutable node identity survives edits to neighbouring paragraphs.
    // Matching only the text could target a copy or a different paragraph.
    let mut at = None;
    let mut duplicate = false;
    prose.doc().for_each(&mut |child, offset, _| {
        if child.ptr_eq(block) {
            duplicate |= at.is_some();
            let empty = child.ty().name() == "paragraph" && child.content().size() == 0;
            at = Some(if empty {
                offset
            } else {
                offset + child.node_size()
            });
        }
    });
    let Some(at) = at.filter(|_| !duplicate) else {
        return false;
    };
    let Some(blocks) = image_blocks(prose.schema(), images) else {
        return false;
    };
    let mut tr = prose.state().tr();
    close_history(&mut tr);
    tr.set_origin(TransactionOrigin::Paste);
    // Leave the writer's current selection mapped through the insertion.
    if tr.insert(at, Fragment::from(blocks)).is_err() || !tr.doc_changed() || !prose.apply(tr) {
        return false;
    }
    prose.close_history();
    true
}

pub(super) fn paste_source(editor: &mut Editor, alt: &str, url: &str) -> bool {
    if editor.marked_range().is_some() {
        return false;
    }
    let md = Writer::dropped_images_markdown(&[(alt.to_owned(), url.to_owned())]);
    // Replacing an identical selection is a successful paste too. The editor
    // collapses the selection but records no edit. Don't offer a second insert.
    !md.is_empty() && editor.insert(&md).is_ok()
}

pub(super) fn paste_visual(prose: &mut ProseEngine, alt: &str, url: &str) -> bool {
    if prose.preedit().is_some() || !prose.insert_image(url, alt) {
        return false;
    }
    // The trailing paragraph belongs to the image insertion. Subsequent typing
    // in that paragraph must start its own undo group.
    prose.close_history();
    true
}

impl Writer {
    pub(in crate::desktop) fn upload_anchor(&mut self, inline: bool) -> Option<UploadAnchor> {
        if self.read_only || self.prose.preedit().is_some() || self.editor.marked_range().is_some()
        {
            return None;
        }
        if self.is_prose_mode() {
            let selection = self.prose.selection();
            let pos = selection.resolved_head();
            return (selection.empty() && pos.depth > 0)
                .then(|| UploadAnchor::Visual(pos.node(1).clone()));
        }
        let range = self.editor.document.selection().range();
        if !range.is_empty() {
            return None;
        }
        let source = self.markdown_source();
        let at = if inline {
            range.start
        } else {
            let end = source[range.start..]
                .find('\n')
                .map_or(source.len(), |n| range.start + n);
            end - usize::from(source[..end].ends_with('\r'))
        };
        self.editor.document.anchor(at).map(UploadAnchor::Source)
    }

    pub(in crate::desktop) fn finish_anchored_upload(
        &mut self,
        anchor: &UploadAnchor,
        links: &[(String, String)],
        inline: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only || self.prose.preedit().is_some() || self.editor.marked_range().is_some()
        {
            return false;
        }
        match anchor {
            UploadAnchor::Visual(block) if self.is_prose_mode() => {
                if !insert_visual_at(&mut self.prose, block, links) {
                    return false;
                }
                self.after_prose_edit(window, cx);
            }
            UploadAnchor::Source(anchor) if !self.is_prose_mode() => {
                let Some(at) = self.editor.document.resolve_anchor(anchor) else {
                    return false;
                };
                if !insert_source_at(
                    &mut self.editor,
                    &Self::dropped_images_markdown(links),
                    at,
                    inline,
                    true,
                ) {
                    return false;
                }
                self.changed(window, cx);
            }
            _ => return false,
        }
        self.selected_card = None;
        self.image_resize = None;
        self.prose_overlay_dirty = true;
        true
    }

    pub(in crate::desktop) fn dropped_images_markdown(images: &[(String, String)]) -> String {
        let Some(blocks) = image_blocks(&starter::schema(), images) else {
            return String::new();
        };
        // The normal serializer escapes Markdown punctuation, protects literal
        // size-like captions, and encloses destinations containing parentheses.
        MarkdownFormat::default().serialize_fragment(&Fragment::from(blocks))
    }

    pub(in crate::desktop) fn insert_dropped_images(
        &mut self,
        images: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only || self.prose.preedit().is_some() || self.editor.marked_range().is_some()
        {
            return false;
        }
        let visual = self.is_prose_mode();
        let inserted = if visual {
            insert_visual(&mut self.prose, images)
        } else {
            insert_source(&mut self.editor, &Self::dropped_images_markdown(images))
        };
        if !inserted {
            return false;
        }
        self.slash = None;
        self.selected_card = None;
        self.image_resize = None;
        self.prose_overlay_dirty = true;
        if visual {
            self.after_prose_edit(window, cx);
        } else {
            self.caret_placed = true;
            self.changed(window, cx);
        }
        self.focus(window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn images() -> [(String, String); 2] {
        [
            (
                "图 [1] **粗体** _斜体_ &amp;".into(),
                "https://cdn.example.org/a(1)[2].png".into(),
            ),
            ("原名|640".into(), "assets/a%20b.png".into()),
        ]
    }

    fn check_images(markdown: &str, first: usize) {
        let loaded = ProseEngine::from_markdown(markdown);
        assert!(loaded.load_error().is_none());
        for (i, (alt, url)) in images().iter().enumerate() {
            let node = loaded.doc().child(first + i).child(0);
            assert_eq!(node.ty().name(), "image");
            assert_eq!(node.attrs()["alt"].as_str(), Some(alt.as_str()));
            assert_eq!(node.attrs()["src"].as_str(), Some(url.as_str()));
            assert!(
                node.attrs()
                    .get("width")
                    .is_none_or(serde_json::Value::is_null)
            );
        }
    }

    #[test]
    fn placeholder_replaces_cleanly_even_after_surrounding_edits() {
        let mut editor = Editor::new("Intro paragraph\n\n\n\nMore typing");
        editor.set_source_mode(true);
        let at = "Intro paragraph\n\n".len();
        let anchor = editor.document.anchor(at).unwrap();
        let end = editor.document.source().len();
        editor.document.replace(end..end, " here!").unwrap();
        let clean = "Intro paragraph\n\n\n\nMore typing here!";
        assert_eq!(editor.document.source(), clean);
        assert_eq!(editor.document.snapshot().source.as_ref(), clean);
        let at = editor.document.resolve_anchor(&anchor).unwrap();
        let md = Writer::dropped_images_markdown(&[(
            "shot".into(),
            "https://cdn.example.com/1.png".into(),
        )]);
        assert!(insert_source_at(&mut editor, &md, at, true, true));
        let replaced =
            "Intro paragraph\n\n![shot](https://cdn.example.com/1.png)\n\nMore typing here!";
        assert_eq!(editor.document.source(), replaced);
        assert_eq!(editor.selection(), Selection::caret(replaced.len()));
        editor.undo();
        assert_eq!(editor.document.source(), clean);
        assert_eq!(editor.selection(), Selection::caret(clean.len()));
    }

    #[test]
    fn user_links_and_legacy_tokens_are_never_treated_as_upload_markers() {
        for original in [
            "![original](assets/1.png) keep this [link](#marktype-upload-7)",
            "![已改写](#marktype-upload-7)",
            "![Uploading image…](#marktype-upload-7) ![Uploading image…](#marktype-upload-7)",
        ] {
            let mut editor = Editor::new(original);
            editor.set_source_mode(true);
            let gap = editor.document.anchor(original.len()).unwrap();
            assert!(!editor.document.can_undo());
            editor.document.replace(0..0, "保留 ").unwrap();
            let edited = format!("保留 {original}");
            let selection = Selection { anchor: 6, head: 0 };
            editor.select(selection).unwrap();
            let at = editor.document.resolve_anchor(&gap).unwrap();
            let md = Writer::dropped_images_markdown(&images());
            assert!(insert_source_at(&mut editor, &md, at, false, true));
            assert_eq!(editor.document.source(), format!("{edited}\n\n{md}"));
            assert_eq!(editor.selection(), selection);
            editor.undo();
            assert_eq!(editor.document.source(), edited);
        }
    }

    #[test]
    fn delayed_visual_upload_tracks_only_the_same_unchanged_block() {
        let mut prose = ProseEngine::from_markdown("before\n\nanchor\n\nafter");
        let anchor = prose.doc().child(1).clone();
        let copy = ProseEngine::from_markdown("anchor").doc().child(0).clone();
        assert!(!insert_visual_at(&mut prose, &copy, &images()));
        assert!(prose.insert_text("new "));
        let edited = prose.to_markdown();
        let head = prose.selection().head();
        assert!(insert_visual_at(&mut prose, &anchor, &images()));
        assert_eq!(prose.selection().head(), head);
        check_images(&prose.to_markdown(), 2);
        assert!(prose.undo());
        assert_eq!(prose.to_markdown(), edited);
        let changed = prose.doc().child(0).clone();
        assert!(prose.insert_text("changed "));
        assert!(!insert_visual_at(&mut prose, &changed, &images()));
    }

    #[test]
    fn single_screenshot_markdown_pastes_inline_at_the_source_caret() {
        let mut editor = Editor::new("前后");
        editor.set_source_mode(true);
        editor.select(Selection::caret("前".len())).unwrap();
        assert!(paste_source(&mut editor, "截图 [1]", "assets/a(1).png"));
        assert_eq!(
            editor.document.source(),
            r"前![截图 \[1\]](<assets/a(1).png>)后"
        );
        editor.undo();
        assert_eq!(editor.document.source(), "前后");
    }

    #[test]
    fn pasting_over_the_same_link_consumes_the_selection_without_an_extra_edit() {
        let original = "前选中后";
        let mut editor = Editor::new(original);
        editor.set_source_mode(true);
        let selection = Selection {
            anchor: "前选中".len(),
            head: "前".len(),
        };
        editor.select(selection).unwrap();
        assert!(paste_source(&mut editor, "image", "a.png"));
        let end = "前![image](a.png)".len();
        editor
            .select(Selection {
                anchor: end,
                head: "前".len(),
            })
            .unwrap();
        assert!(paste_source(&mut editor, "image", "a.png"));
        assert_eq!(editor.document.source(), "前![image](a.png)后");
        assert_eq!(editor.selection(), Selection::caret(end));
        editor.undo();
        assert_eq!(editor.document.source(), original);
        assert_eq!(editor.selection(), selection);
    }

    #[test]
    fn paste_does_not_use_uncommitted_ime_offsets() {
        let mut editor = Editor::new("正文");
        editor.set_source_mode(true);
        editor.mark(Some(0..0), "中", None).unwrap();
        assert!(!paste_source(&mut editor, "image", "a.png"));
        assert_eq!(editor.marked_range(), Some(0.."中".len()));
        assert_eq!(editor.document.source(), "正文");
    }

    #[test]
    fn typing_after_visual_paste_undoes_separately() {
        let mut prose = ProseEngine::from_markdown("");
        assert!(paste_visual(&mut prose, "image", "a.png"));
        let image_only = prose.to_markdown();
        assert!(prose.insert_text("after"));
        assert!(prose.undo());
        assert_eq!(prose.to_markdown(), image_only);
        assert!(prose.undo());
        assert!(prose.is_empty());
    }

    #[test]
    fn repeated_drops_keep_one_final_line_ending_and_undo_independently() {
        for eol in ["\n", "\r\n"] {
            let original = format!("first{eol}");
            let mut editor = Editor::new(&original);
            editor.set_source_mode(true);
            let all = Selection {
                anchor: original.len(),
                head: 0,
            };
            editor.select(all).unwrap();
            assert!(insert_source(&mut editor, "![](a.png)"));
            let first = format!("first{eol}{eol}![](a.png){eol}");
            assert_eq!(editor.document.source(), first);
            assert!(insert_source(&mut editor, "![](b.png)"));
            assert_eq!(
                editor.document.source(),
                format!("{first}{eol}![](b.png){eol}")
            );
            editor.undo();
            assert_eq!(editor.document.source(), first);
            editor.undo();
            assert_eq!(editor.document.source(), original);
            assert_eq!(editor.selection(), all);
        }
    }

    #[test]
    fn copied_markdown_and_visual_drop_preserve_names_and_urls() {
        check_images(&Writer::dropped_images_markdown(&images()), 0);
        let mut prose = ProseEngine::from_markdown("");
        assert!(insert_visual(&mut prose, &images()));
        assert_eq!(prose.doc().child_count(), 3);
        assert!(prose.insert_text("after"));
        assert_eq!(prose.doc().child(2).text_content(), "after");
        check_images(&prose.to_markdown(), 0);
        assert!(prose.undo());
        assert!(prose.undo());
        assert!(prose.is_empty());
    }

    #[test]
    fn visual_drop_preserves_select_all_and_undo_restores_the_document() {
        let original = "first\n\nsecond\n";
        let mut prose = ProseEngine::from_markdown(original);
        assert!(prose.select_all());
        assert!(insert_visual(&mut prose, &images()));
        assert!(prose.markdown().starts_with(original));
        check_images(&prose.to_markdown(), 2);
        assert!(prose.undo());
        assert_eq!(prose.to_markdown(), original);
        assert!(prose.redo());
        check_images(&prose.to_markdown(), 2);
    }

    #[test]
    fn source_drop_preserves_reversed_selection_and_crlf_in_one_undo_step() {
        let original = "first\r\nsecond\r\n";
        let mut editor = Editor::new(original);
        editor.set_source_mode(true);
        let selection = Selection { anchor: 3, head: 1 };
        editor.select(selection).unwrap();
        let md = Writer::dropped_images_markdown(&images());
        assert!(insert_source(&mut editor, &md));
        let expected = format!(
            "first\r\n\r\n{}\r\n\r\nsecond\r\n",
            md.replace('\n', "\r\n")
        );
        assert_eq!(editor.document.source(), expected);
        check_images(editor.document.source(), 1);
        editor.undo();
        assert_eq!(editor.document.source(), original);
        assert_eq!(editor.selection(), selection);
        editor.redo();
        assert_eq!(editor.document.source(), expected);
    }
}
