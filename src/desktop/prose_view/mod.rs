//! Native GPUI recursive block-tree renderer for MarkType's ProseMirror engine.
//!
//! Renders the live [`crate::rich_editor::model::Node`] tree directly into
//! GPUI elements (real persistent table grids with in-cell editing, rounded
//! syntax-highlighted code cards with line numbers, GitHub Callouts, nested
//! lists & interactive task checkboxes, inline images, horizontal rules, and
//! hover block controls) while sharing one unified [`ProseLayout`] for
//! cross-block selection, caret placement, IME geometry, and vertical navigation.

mod blocks;
mod bubble_menu;
mod canvas;
mod hooks;
mod images;
mod inline;
mod layout;
mod preview;
mod slash_overlays;
mod text_element;

#[cfg(test)]
mod tests;

pub(super) use bubble_menu::{
    floating_palette, render_block_drag_ghost, render_prose_bubble_menu, render_prose_link_popover,
};
pub(super) use canvas::render_prose_canvas;
pub(super) use images::{ImageLocation, render_image_card, render_inline_badge_image};
pub(super) use inline::parse_hex_rgb;
pub(super) use layout::{BlockDrag, ProseLayout};
pub(super) use slash_overlays::{render_slash_preview_card, render_slash_table_picker};
