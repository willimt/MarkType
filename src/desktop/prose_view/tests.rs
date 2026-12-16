use super::canvas::estimate_text;
use super::layout::{ProseLayout, virtual_block_window, virtual_viewport};
use super::preview::compute_table_col_shares;
use gpui_kit::*;

#[::core::prelude::v1::test]
fn frontmatter_card_uses_the_metadata_delimiter() {
    let expected = vec![("url".to_owned(), vec!["https://host/?a=b".to_owned()])];
    for (raw, toml) in [
        (r#"url = "https://host/?a=b""#, true),
        ("url: https://host/?a=b", false),
    ] {
        assert_eq!(
            super::images::parse_frontmatter_entries(raw, toml),
            expected
        );
    }
}

#[::core::prelude::v1::test]
fn table_col_shares_balance_short_and_long_columns_and_keep_empty_tables_even() {
    let empty = crate::prose_engine::ProseEngine::from_markdown(
        "|   |   |   |\n| --- | --- | --- |\n|   |   |   |\n",
    );
    let shares = compute_table_col_shares(empty.doc().child(0));
    assert_eq!(shares.len(), 3);
    assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    assert!((shares[0] - shares[1]).abs() < 1e-4);
    assert!((shares[1] - shares[2]).abs() < 1e-4);

    let api = crate::prose_engine::ProseEngine::from_markdown(
        "| 参数 | 类型 | 必填 | 说明 |\n| --- | --- | --- | --- |\n| deviceId | string | 是 | 平台设备唯一标识，作为连接 MQTT 服务时的 clientId 与 username 使用 |\n",
    );
    let shares = compute_table_col_shares(api.doc().child(0));
    assert_eq!(shares.len(), 4);
    assert!((shares.iter().sum::<f32>() - 1.0).abs() < 1e-4);
    assert!(
        shares[3] > shares[2] * 3.0,
        "description column should be substantially wider than short column: {shares:?}"
    );
    assert!(
        shares[2] >= 0.10,
        "short column must retain a readable minimum share: {shares:?}"
    );
}

#[::core::prelude::v1::test]
fn prose_layout_table_at_distinguishes_table_interior_from_side_margins() {
    let mut layout = ProseLayout::default();
    layout.push_table_bounds(
        12,
        Bounds::new(point(px(200.), px(100.)), size(px(600.), px(140.))),
    );
    // Clicks in the blank left/right margin on the same horizontal row must NOT hit the table.
    assert_eq!(layout.table_at(point(px(80.), px(160.))), None);
    assert_eq!(layout.table_at(point(px(860.), px(160.))), None);
    // Clicks above/below the table box must NOT hit the table.
    assert_eq!(layout.table_at(point(px(400.), px(90.))), None);
    assert_eq!(layout.table_at(point(px(400.), px(250.))), None);
    // Click inside the table box hits the table.
    assert_eq!(layout.table_at(point(px(210.), px(160.))), Some(12));
    assert_eq!(layout.table_at(point(px(790.), px(230.))), Some(12));
}

#[::core::prelude::v1::test]
fn height_estimates_borrow_plain_text_and_preserve_formatted_content() {
    let prose = crate::prose_engine::ProseEngine::from_markdown(
        "# 简介 🙂\n\nPlain 中文 text.\n\nMixed **bold** and `code`.\n",
    );
    for index in 0..2 {
        let node = prose.doc().child(index);
        let text = estimate_text(node);
        assert!(matches!(text, std::borrow::Cow::Borrowed(_)));
        assert_eq!(text, node.text_content());
    }
    let formatted = prose.doc().child(2);
    assert!(formatted.child_count() > 1);
    assert_eq!(estimate_text(formatted), formatted.text_content());
}

#[::core::prelude::v1::test]
fn medium_documents_render_a_buffered_first_screen_and_cover_scroll_updates() {
    let mut layout = ProseLayout::default();
    layout.total_blocks = 96;
    assert!(layout.is_virtualized());
    let heights = vec![40.0; layout.total_blocks];
    let (initial, margin) = virtual_viewport(px(0.), px(800.));
    assert_eq!(initial, 800.0);
    let (start, end, _, _) = virtual_block_window(&heights, 0.0, initial, margin);
    assert_eq!(start, 0);
    assert!(end < heights.len() / 2);
    assert!(heights[..end].iter().sum::<f32>() >= initial + 480.0);

    // A background tab can still have the old bounds after maximizing the window.
    let (previous, margin) = virtual_viewport(px(500.), px(1600.));
    assert!(previous + margin >= 1600.0);

    let (height, margin) = virtual_viewport(px(700.), px(800.));
    assert_eq!(height, 700.0);
    let scroll = 1960.0;
    let (start, end, top, bottom) = virtual_block_window(&heights, scroll, height, margin);
    assert!(start > 0 && end < heights.len());
    assert_eq!(top, heights[..start].iter().sum::<f32>());
    assert_eq!(bottom, heights[end..].iter().sum::<f32>());
    assert!(top <= scroll - 480.0);
    assert!(top + heights[start..end].iter().sum::<f32>() >= scroll + height + 480.0);
}

#[::core::prelude::v1::test]
fn jumps_to_the_end_keep_the_last_viewport_filled_after_scroll_clamping() {
    let heights = [40.0; 100];
    let (height, margin) = virtual_viewport(px(1600.), px(1700.));
    for scroll in [3960.0, 6000.0] {
        let (start, end, top, bottom) = virtual_block_window(&heights, scroll, height, margin);
        assert_eq!(end, heights.len());
        assert_eq!(bottom, 0.0);
        assert_eq!(top, heights[..start].iter().sum::<f32>());
        assert!(heights[start..end].iter().sum::<f32>() >= height + margin);
    }
}

#[::core::prelude::v1::test]
fn scrolling_reuses_block_offsets_and_invalidates_them_on_ime_and_edits() {
    let mut layout = ProseLayout::default();
    let mut prose = crate::prose_engine::ProseEngine::from_markdown(
        "A🙂\n\n- a\n- b\n- c\n\n- [ ] x\n- [x] y\n\nLast\n",
    );
    let count = prose.doc().child_count();
    assert_eq!(
        layout.block_start(&prose, count),
        (prose.doc().content().size(), prose.drag_unit_count())
    );
    assert_eq!(layout.block_start(&prose, 3).1, 6);
    layout.clear();
    assert_eq!(layout.block_start(&prose, 1), (5, 1));
    prose.set_text_selection(1, 1);
    prose.set_preedit("pin");
    assert_eq!(layout.block_start(&prose, 1), (8, 1));
    prose.cancel_preedit();
    assert_eq!(layout.block_start(&prose, 1), (5, 1));
    assert!(prose.insert_text("拼"));
    assert_eq!(layout.block_start(&prose, 1), (6, 1));
    assert_eq!(layout.block_start(&prose, 0), (0, 0));
    assert!(prose.undo());
    assert_eq!(layout.block_start(&prose, 1), (5, 1));
}

#[::core::prelude::v1::test]
fn reconcile_measured_heights_preserves_untouched_blocks_on_insert_and_delete() {
    let mut layout = ProseLayout::default();
    let metrics = (16.0_f32, 720.0_f32);
    layout.reconcile_measured_heights(metrics, 1000, 0);
    for (i, h) in layout.measured_heights.iter_mut().enumerate() {
        *h = 40.0 + (i % 10) as f32 * 8.0;
    }
    let before_500 = layout.measured_heights[499];
    let after_500 = layout.measured_heights[500];

    // Inserting 2 blocks at block 500 preserves all measured heights before and after.
    layout.reconcile_measured_heights(metrics, 1002, 500);
    assert_eq!(layout.measured_heights.len(), 1002);
    assert_eq!(layout.measured_heights[499], before_500);
    assert_eq!(layout.measured_heights[500], 0.0);
    assert_eq!(layout.measured_heights[501], 0.0);
    assert_eq!(layout.measured_heights[502], after_500);

    // Deleting those 2 blocks restores exact prior alignment.
    layout.reconcile_measured_heights(metrics, 1000, 500);
    assert_eq!(layout.measured_heights.len(), 1000);
    assert_eq!(layout.measured_heights[499], before_500);
    assert_eq!(layout.measured_heights[500], after_500);

    // Changing font size or column width triggers a full reset.
    layout.reconcile_measured_heights((18.0, 720.0), 1000, 500);
    assert!(layout.measured_heights.iter().all(|&h| h == 0.0));
}
