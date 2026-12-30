//! MarkType — Native local-first Markdown editor and Typst/HTML publishing studio.
//!
//! Core modules (`document`, `markdown`, `projection`, `editing`, `search`,
//! `storage`, `session`, `preferences`, `export`) compile cleanly without GUI
//! dependencies when `--no-default-features` is used.

rust_i18n::i18n!("locales", fallback = "en");

pub mod document;
pub mod editing;
pub mod export;
pub mod i18n;
pub(crate) mod image_size;
pub(crate) mod latex;
pub mod markdown;
pub(crate) mod mdast_tree;
pub(crate) mod mv_core;
pub mod preferences;
pub mod projection;
pub mod prose_engine;
pub mod rich_editor;
pub mod search;
pub mod session;
pub(crate) mod sort;
pub mod storage;
pub mod updater;

#[cfg(feature = "desktop")]
extern crate gpui_kit as gpui;
#[cfg(feature = "desktop")]
pub mod desktop;
