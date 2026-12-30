use super::commands::transcode_bmp_to_png;
use super::*;

#[::core::prelude::v1::test]
fn undoing_an_image_invalidates_the_card_before_delete() {
    let md = "First\n\nImportant second paragraph\n";
    let mut prose = crate::prose_engine::ProseEngine::from_markdown(md);
    assert!(prose.set_text_selection(2, 2));
    assert!(prose.insert_image("foo.png", "photo"));
    let position = prose.adjacent_image_block(false).unwrap();
    let selected = CardTarget::new(&prose, position);
    assert_eq!(selected.resolve(&prose), Some(position));
    assert!(prose.undo());
    assert_eq!(
        prose.doc().node_at(position).unwrap().text_content(),
        "Important second paragraph"
    );
    assert_eq!(selected.resolve(&prose), None);
    assert!(prose.redo());
    assert_eq!(selected.resolve(&prose), None);
    let fresh = CardTarget::new(&prose, position);
    prose.set_markdown(md);
    assert_eq!(fresh.resolve(&prose), None);
    assert_eq!(prose.to_markdown(), md);
}

#[::core::prelude::v1::test]
fn grouped_heights_follow_measurement_resize_and_wrap_changes() {
    let mut heights = SourceVirtualState::default();
    let metrics = (14., 720.);
    heights.reconcile(metrics, 400, |_| 20.);
    heights.measure(0, 60.);
    heights.measure(128, 40.);
    heights.measure(399, 80.);
    heights.reconcile(metrics, 400, |_| {
        panic!("unchanged metrics should reuse measurements")
    });
    assert_eq!(heights.line_y(128), 128. * 20. + 40.);
    assert_eq!(heights.line_y(399), 399. * 20. + 60.);
    heights.reconcile(metrics, 256, |_| 20.);
    assert_eq!(heights.line_y(256), 256. * 20. + 60.);
    heights.reconcile(metrics, 410, |_| 20.);
    assert_eq!(heights.line_y(410), 410. * 20. + 60.);
    heights.reconcile((14., 400.), 410, |_| 30.);
    assert_eq!(heights.line_y(410), 410. * 30.);
}

#[::core::prelude::v1::test]
fn indexed_source_position_tracks_utf8_crlf_and_undo() {
    let mut editor = Editor::new("甲\r\n🙂文\n");
    editor.set_source_mode(true);
    for (prefix, expected) in [
        ("", (1, 1)),
        ("甲", (1, 2)),
        ("甲\r", (1, 2)),
        ("甲\r\n", (2, 1)),
        ("甲\r\n🙂", (2, 2)),
        ("甲\r\n🙂文\n", (3, 1)),
    ] {
        editor
            .document
            .select(Selection::caret(prefix.len()))
            .unwrap();
        assert_eq!(source_line_col(&editor), expected);
    }
    editor.insert("new\n🙂").unwrap();
    assert_eq!(source_line_col(&editor), (4, 2));
    editor.undo();
    assert_eq!(source_line_col(&editor), (3, 1));
}

#[::core::prelude::v1::test]
fn source_status_uses_committed_offsets_until_ime_commit() {
    let mut editor = Editor::new("首行\r\n😀河");
    editor.set_source_mode(true);
    let at = "首行\r\n".len();
    editor.select(Selection::caret(at)).unwrap();
    for preedit in ["he", "字", "zhongwen🐟超长候选"] {
        editor.mark(None, preedit, None).unwrap();
        assert_eq!(source_line_col(&editor), (2, 1));
    }
    assert!(editor.cancel_composition());
    assert_eq!(source_line_col(&editor), (2, 1));
    editor.mark(None, "he", None).unwrap();
    editor.commit_composition(Some("河🌊")).unwrap();
    assert_eq!(source_line_col(&editor), (2, 3));
    assert_eq!(editor.document.source(), "首行\r\n河🌊😀河");
}

#[::core::prelude::v1::test]
fn source_save_does_not_mark_outdated_preview_as_synced() {
    use crate::prose_engine::ProseEngine;

    for saved in ["new\r\nnext", "new\nnext"] {
        let mut editor = Editor::new("old\r\nnext");
        let mut prose = ProseEngine::from_markdown(editor.document.source());
        let mut synced = editor.document.revision();
        editor.set_source_mode(true);
        editor.document.replace(0..3, "new").unwrap();
        accept_saved_text(&mut editor, &mut prose, &mut synced, saved);
        assert!(!accept_saved_text(
            &mut editor,
            &mut prose,
            &mut synced,
            saved
        ));
        assert_eq!(editor.document.source(), saved);
        assert_ne!(synced, editor.document.revision());

        prose.set_markdown(editor.document.source());
        editor.set_source_mode(false);
        prose.set_text_selection(1, 1);
        assert!(prose.insert_text("!"));
        assert_eq!(prose.to_markdown().trim_end(), format!("!{saved}"));
        assert!(prose.undo());
        assert_eq!(prose.to_markdown().trim_end(), saved);
    }
}

#[::core::prelude::v1::test]
fn source_and_visual_cursors_have_different_units() {
    let mut editor = Editor::new("中🙂**文**");
    let mut prose = crate::prose_engine::ProseEngine::from_markdown(editor.document.source());
    // Position 4 follows the emoji in prose but falls in a UTF-8 sequence in source.
    restore_cursor(&mut editor, &mut prose, 4);
    assert_eq!(prose.selection().head(), 4);
    editor.set_source_mode(true);
    restore_cursor(&mut editor, &mut prose, 4);
    assert_eq!(editor.document.selection(), Selection::caret(3));
    restore_cursor(&mut editor, &mut prose, "中🙂".len());
    assert_eq!(editor.document.selection(), Selection::caret(7));
}

#[::core::prelude::v1::test]
fn view_switch_replaces_the_old_source_selection_with_the_latest_caret() {
    let text = "foo foo foo";
    let mut editor = Editor::new(text);
    let mut prose = crate::prose_engine::ProseEngine::from_markdown(text);
    editor.set_source_mode(true);
    editor.select(Selection { anchor: 7, head: 0 }).unwrap();
    editor.set_source_mode(false);
    transfer_view_selection(&mut editor, &mut prose);
    assert_eq!(
        (prose.selection().anchor(), prose.selection().head()),
        (8, 1)
    );
    prose.set_text_selection(12, 12);
    editor.set_source_mode(true);
    transfer_view_selection(&mut editor, &mut prose);
    editor.insert("!").unwrap();
    assert_eq!(editor.document.source(), "foo foo foo!");
}

#[::core::prelude::v1::test]
fn view_selection_maps_repeated_unicode_across_crlf_and_avoids_hidden_tokens() {
    let text = "# 甲🙂\r\n\r\n**甲🙂**";
    let mut editor = Editor::new(text);
    let mut prose = crate::prose_engine::ProseEngine::from_markdown(text);
    let start = text.rfind('甲').unwrap();
    let selected = Selection {
        anchor: start + "甲🙂".len(),
        head: start,
    };
    editor.set_source_mode(true);
    editor.select(selected).unwrap();
    editor.set_source_mode(false);
    transfer_view_selection(&mut editor, &mut prose);
    assert_eq!(
        (prose.selection().anchor(), prose.selection().head()),
        (9, 6)
    );
    editor.set_source_mode(true);
    transfer_view_selection(&mut editor, &mut prose);
    assert_eq!(editor.selection(), selected);
    editor.set_source_mode(false);
    prose.set_text_selection(1, 9);
    editor.set_source_mode(true);
    transfer_view_selection(&mut editor, &mut prose);
    assert!(editor.selection().range().is_empty());
    assert_eq!(editor.selection().head, selected.anchor);
}

#[::core::prelude::v1::test]
fn repeated_saves_preserve_source_edits_selection_and_undo() {
    let mut editor = Editor::new("old\r\n中文🙂");
    let initial_revision = editor.document.revision();
    editor.set_source_mode(true);
    editor.document.replace(0..3, "new").unwrap();
    let crlf = "new\r\n中文🙂";
    let lf = "new\n中文🙂";
    let selected = Selection {
        anchor: crlf.len(),
        head: 5,
    };
    editor.document.select(selected).unwrap();
    for _ in 0..2 {
        assert!(!apply_saved_line_endings(&mut editor, crlf));
        assert_eq!(editor.document.source(), crlf);
        assert_ne!(editor.document.revision(), initial_revision);
    }
    assert!(apply_saved_line_endings(&mut editor, lf));
    assert_eq!(
        editor.document.selection(),
        Selection {
            anchor: lf.len(),
            head: 4
        }
    );
    assert!(apply_saved_line_endings(&mut editor, crlf));
    assert_eq!(editor.document.selection(), selected);
    assert!(editor.document.undo());
    assert_eq!(editor.document.source(), lf);
    assert!(editor.document.undo());
    assert_eq!(editor.document.source(), crlf);
    assert!(editor.document.undo());
    assert_eq!(editor.document.source(), "old\r\n中文🙂");
}

#[::core::prelude::v1::test]
fn transcodes_windows_32bit_zero_alpha_bmp_screenshot_to_opaque_png() {
    // Minimal 2x1 32-bit bottom-up BMP with alpha=0 (typical Windows CF_DIB screenshot)
    let mut bmp = Vec::new();
    let pixel_offset: u32 = 54;
    let file_size: u32 = pixel_offset + 8;
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&[0u8; 4]);
    bmp.extend_from_slice(&pixel_offset.to_le_bytes());
    // BITMAPINFOHEADER (40 bytes)
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&2i32.to_le_bytes()); // width = 2
    bmp.extend_from_slice(&1i32.to_le_bytes()); // height = 1
    bmp.extend_from_slice(&1u16.to_le_bytes()); // planes = 1
    bmp.extend_from_slice(&32u16.to_le_bytes()); // bpp = 32
    bmp.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    bmp.extend_from_slice(&[0u8; 20]);
    // Pixels: BGRA (red pixel, blue pixel, both with alpha=0)
    bmp.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);

    let png = transcode_bmp_to_png(&bmp).expect("BMP should transcode to PNG");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(decoded.dimensions(), (2, 1));
    assert_eq!(decoded.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(decoded.get_pixel(1, 0).0, [0, 0, 255, 255]);
}

#[::core::prelude::v1::test]
fn widening_the_editor_keeps_the_virtual_window_inside_the_document() {
    let mut lines = SourceVirtualState::default();
    lines.reconcile((14., 600.), 400, |_| 40.);
    let view_h = 900.;
    let old_top = lines.line_y(400) - view_h;
    lines.reconcile((14., 900.), 400, |_| 20.);
    let height = lines.line_y(400);
    assert!(old_top > height);
    assert_eq!(reflow_window_top(old_top, height, view_h), 7100.);
    assert_eq!(reflow_window_top(1250., height, view_h), 1250.);
    assert_eq!(reflow_window_top(old_top, 400., view_h), 0.);
}

#[::core::prelude::v1::test]
fn toggling_docks_preserves_the_window_center_when_the_column_fits() {
    let window = 1920.0;
    let column = crate::preferences::ColumnTier::Standard.width_px();
    // Panel widths include their resize handles. Switch sides, then close the outline.
    for (left, right) in [
        (0., 0.),
        (234., 0.),
        (0., 234.),
        (258., 234.),
        (258., 0.),
        (0., 0.),
    ] {
        let viewport = WriterViewport::new(window, left, right);
        for prose in [true, false] {
            let (cap, _, _) = resolve_column_layout(column, prose, viewport.width);
            let center = left + viewport.width * 0.5 - viewport.column_shift(cap);
            assert_eq!(center, window * 0.5);
        }
    }
}

#[::core::prelude::v1::test]
fn narrow_docks_limit_the_shift_and_reflow_full_width_content_immediately() {
    let column = crate::preferences::ColumnTier::Standard.width_px();
    let left = WriterViewport::new(1280., 234., 0.);
    let right = WriterViewport::new(1280., 0., 234.);
    let (cap, _, _) = resolve_column_layout(column, true, left.width);
    assert_eq!(left.column_shift(cap), 41.);
    assert_eq!(right.column_shift(cap), -41.);
    assert_eq!(left.column_shift(None), 0.);
    assert_eq!(
        effective_prose_column(COLUMN_FULL_SENTINEL, left.width),
        924.
    );

    let compact = WriterViewport::new(1040., 0., 234.);
    let (cap, _, right_pad) = resolve_column_layout(column, true, compact.width);
    assert_eq!(right_pad, 36.);
    assert_eq!(compact.column_shift(cap), 0.);
    assert_eq!(effective_prose_column(column, compact.width), 684.);
}

#[::core::prelude::v1::test]
fn minimum_window_keeps_space_for_block_actions_without_wide_page_margins() {
    let pane = WriterViewport::new(760., 258., 0.);
    for column in [640., COLUMN_FULL_SENTINEL] {
        let (_, left, right) = resolve_column_layout(column, true, pane.width);
        assert_eq!((left, right), (4., 24.));
        assert_eq!(effective_prose_column(column, pane.width), 400.);
        let (_, left, right) = resolve_column_layout(column, false, pane.width);
        assert_eq!((left, right), (20., 20.));
    }
}

#[::core::prelude::v1::test]
fn column_layout_tiers_stay_distinct_on_compact_and_wide_screens() {
    // 13" MacBook (1280 DIP minus 216 DIP TOC = 1064 DIP available)
    let avail_13 = 1064.0;
    let narrow = effective_prose_column(640.0, avail_13);
    let standard = effective_prose_column(720.0, avail_13);
    let wide = effective_prose_column(840.0, avail_13);
    let full = effective_prose_column(COLUMN_FULL_SENTINEL, avail_13);
    assert_eq!(narrow, 640.0);
    assert_eq!(standard, 720.0);
    assert_eq!(wide, 840.0);
    assert!(
        full > wide + 80.0,
        "full ({full}) must exceed wide ({wide})"
    );

    // 27" desktop (1920 DIP minus 216 DIP TOC = 1704 DIP available)
    let avail_27 = 1704.0;
    assert_eq!(
        resolve_column_layout(COLUMN_FULL_SENTINEL, true, avail_27).0,
        None
    );
    assert_eq!(effective_prose_column(840.0, avail_27), 840.0);
    assert!(effective_prose_column(COLUMN_FULL_SENTINEL, avail_27) > 1500.0);

    // Source mode honors all 4 tiers instead of clamping narrow/standard/wide to 880.
    assert_eq!(resolve_column_layout(640.0, false, avail_27).0, Some(736.0));
    assert_eq!(resolve_column_layout(720.0, false, avail_27).0, Some(816.0));
    assert_eq!(resolve_column_layout(840.0, false, avail_27).0, Some(936.0));
    assert_eq!(
        resolve_column_layout(COLUMN_FULL_SENTINEL, false, avail_27).0,
        None
    );
}
