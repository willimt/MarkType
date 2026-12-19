//! Offline-first publishing tools. All parsing, file I/O, hashing and optional
//! network work runs on a background worker using an immutable editor snapshot.
mod assets;
mod network;
mod preflight;
mod scan;

pub(crate) use assets::{BundleReport, MergedDocument, bundle, bundle_markdown_name, merge};
pub(crate) use network::Web;
pub(crate) use preflight::{CheckReport, QuickFix, preflight};

use crate::{export::decode_image_path, storage};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

pub(crate) const MAX_CHAPTERS: usize = 256;
const MAX_MARKS: usize = 50_000;

fn text(english: bool, zh: &str, en: &str) -> String {
    if english { en } else { zh }.to_owned()
}

fn cancelled_message(english: bool) -> String {
    text(english, "已取消。", "Cancelled.")
}

pub(crate) fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ["md", "markdown", "mdx"]
                .iter()
                .any(|v| ext.eq_ignore_ascii_case(v))
        })
}

#[derive(Default)]
pub(crate) struct Document {
    pub(crate) title: String,
    pub(crate) path: Option<PathBuf>,
    pub(crate) base: Option<PathBuf>,
    /// Only set for chapters added via an explicit folder selection.
    pub(crate) folder: Option<PathBuf>,
    pub(crate) draft_dir: Option<PathBuf>,
    pub(crate) draft_assets: HashSet<String>,
    /// None for a closed chapter. Live tabs always win over the copy on disk.
    pub(crate) source: Option<String>,
}

impl Document {
    fn load(&mut self, english: bool) -> Result<String, String> {
        if let Some(source) = self.source.take() {
            return Ok(source);
        }
        if let Some(path) = &self.path
            && is_markdown(path)
            && path.is_file()
        {
            let loaded = storage::read_markdown_file(path)
                .map_err(|err| format!("{} · {err}", self.title))?;
            self.base = path.parent().map(Path::to_owned);
            return Ok(loaded.text);
        }
        Err(if english {
            format!("Cannot open {}. Select a Markdown file.", self.title)
        } else {
            format!("无法打开 {}，请选择 Markdown 文件。", self.title)
        })
    }

    /// Only allow relative URLs. In particular, never let a document initiate a
    /// network share lookup or use a Windows drive prefix / alternate stream.
    pub(crate) fn local_path(&self, url: &str, image: bool) -> Option<PathBuf> {
        let decoded = decode_image_path(url);
        if decoded.is_empty() || decoded.starts_with(['/', '\\']) || decoded.contains([':', '\0']) {
            return None;
        }
        let draft = image && self.draft_assets.contains(&decoded);
        let base = if draft {
            self.draft_dir.as_deref()
        } else {
            self.base.as_deref()
        }?;
        let root = if draft {
            base
        } else {
            self.folder.as_deref().unwrap_or(base)
        };
        let mut relative = base.strip_prefix(root).ok()?.to_owned();
        for part in Path::new(&decoded).components() {
            match part {
                Component::ParentDir if relative.pop() => {}
                Component::CurDir => {}
                Component::Normal(part) => {
                    // Do not open a Windows device name, even with an extension.
                    let name = part
                        .to_str()?
                        .split('.')
                        .next()?
                        .trim_end()
                        .to_ascii_uppercase();
                    if matches!(
                        name.as_str(),
                        "AUX" | "CON" | "NUL" | "PRN" | "CONIN$" | "CONOUT$"
                    ) || (name.len() == 4
                        && (name.starts_with("COM") || name.starts_with("LPT"))
                        && name.as_bytes()[3].is_ascii_digit())
                    {
                        return None;
                    }
                    relative.push(part);
                }
                _ => return None,
            }
        }
        let root = root.canonicalize().ok()?;
        let mut path = root.clone();
        // Check each component before descending. A symlink/junction in a
        // supplied directory must not redirect an image read to another tree.
        for part in relative.components() {
            path.push(part);
            let meta = fs::symlink_metadata(&path).ok()?;
            if meta.is_symlink() {
                return None;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return None;
                }
            }
        }
        let path = path.canonicalize().ok()?;
        (path.starts_with(root) && (path.is_file() || (!image && path.is_dir()))).then_some(path)
    }
}

fn web_url(url: &str) -> bool {
    url.get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || url
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
}

fn fragment_slug(frag: &str) -> String {
    crate::mv_core::markdown::github_heading_slug(&crate::export::percent_decode_path(frag))
}

#[cfg(test)]
mod tests;
