//! Image drops preserve the selection's text. Clipboard pastes use the editor's
//! normal insertion point and never add block padding in source mode.

use super::{Editor, Selection, Writer};
use crate::prose_engine::ProseEngine;
use crate::rich_editor::{
    extensions::{history::close_history, starter},
    formats::MarkdownFormat,
    model::{Attrs, Fragment, Node, Schema},
    state::{Selection as ProseSelection, TransactionOrigin},
};
use gpui_kit::{Context, Window};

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
    let (before, after) = source.split_at(at);
    let eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let gap = eol.repeat(2);
    let mut text = String::new();
    if !before.is_empty() && !before.ends_with(&gap) {
        if !before.ends_with('\n') {
            text.push_str(eol);
        }
        text.push_str(eol);
    }
    text.push_str(&markdown.replace('\n', eol));
    let caret = Selection::caret(at + text.len());
    if (!after.is_empty() && after != eol && !after.starts_with(&gap))
        || (after.is_empty() && source.ends_with('\n'))
    {
        text.push_str(eol);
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
