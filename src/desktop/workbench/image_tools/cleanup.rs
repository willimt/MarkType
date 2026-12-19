//! Conservative cleanup. Only MarkType's generated file names are eligible.
//! Compare file names across the whole workspace (including code examples,
//! hidden documents and unsaved tabs) so an ambiguous hit protects every copy.

use super::tr_image;
use crate::desktop::files::move_no_replace;
use crate::storage::is_managed_image_name;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    LazyLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::SystemTime;

const ARCHIVE: &str = ".marktype-image-archive";
const MAX_ENTRIES: usize = 150_000;
const MAX_TEXT: u64 = 512 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Candidate {
    pub path: PathBuf,
    pub bytes: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

impl Candidate {
    fn from_meta(path: PathBuf, meta: &fs::Metadata) -> Option<Self> {
        Some(Self {
            path,
            bytes: meta.len(),
            modified: meta.modified().ok()?,
            created: meta.created().ok(),
        })
    }
}

#[derive(Default)]
pub(super) struct Inventory {
    pub items: Vec<Candidate>,
    pub documents: usize,
    pub skipped_links: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Archive {
    pub dir: PathBuf,
    pub items: Vec<Candidate>,
    pub skipped: usize,
}

pub(super) struct Workspace {
    root: PathBuf,
    folder: PathBuf,
    protected: HashSet<String>,
    english: bool,
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Windows junctions and other reparse points can escape the workspace.
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn is_document(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("readme"))
        || path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "md" | "markdown"
                        | "mdx"
                        | "mdown"
                        | "mkd"
                        | "mkdn"
                        | "mdwn"
                        | "qmd"
                        | "rmd"
                        | "mdtxt"
                        | "txt"
                        | "html"
                        | "htm"
                        | "xhtml"
                        | "css"
                        | "xml"
                        | "svg"
                        | "adoc"
                        | "asciidoc"
                        | "rst"
                        | "org"
                        | "tex"
                        | "typ"
                        | "json"
                        | "toml"
                        | "yaml"
                        | "yml"
                        | "ipynb"
                )
            })
}

// Managed names are ASCII. Decoding only those bytes means an unrelated
// malformed UTF-8 escape (such as %FF) cannot invalidate the entire document
// and hide a valid percent-encoded filename from the safety scan.
fn decode_name_escapes(text: &str) -> std::borrow::Cow<'_, str> {
    static ESCAPE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)(?:%|\\u00)([0-7][0-9a-f])").unwrap());
    ESCAPE.replace_all(text, |cap: &regex::Captures<'_>| {
        char::from(u8::from_str_radix(&cap[1], 16).unwrap()).to_string()
    })
}

impl Workspace {
    pub fn new(root: &Path, assets: &str, english: bool) -> Result<Self, String> {
        let invalid = tr_image(
            english,
            "请先打开文稿文件夹，并使用相对图片目录。",
            "Open a workspace and use a relative assets directory.",
        );
        let assets = assets.trim();
        let folder = Path::new(if assets.is_empty() { "assets" } else { assets });
        if !folder
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
            || folder.starts_with(ARCHIVE)
            || folder.to_string_lossy().contains(':')
        {
            return Err(invalid.into());
        }
        let root = root.canonicalize().map_err(|_| invalid)?;
        if root.parent().is_none() || !root.is_dir() {
            return Err(invalid.into());
        }
        Ok(Self {
            root,
            folder: folder.to_owned(),
            protected: HashSet::new(),
            english,
        })
    }

    pub fn protect(&mut self, text: &str) {
        static NAME: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(
                r"(?i)img-[0-9]{8}-[0-9]{6}-[0-9]{3}-[0-9]+(?:-[0-9]+)?\.(?:png|jpg|webp|gif|svg)",
            )
            .unwrap()
        });
        let mut record = |value: &str| {
            for matched in NAME.find_iter(value) {
                self.protected.insert(matched.as_str().to_ascii_lowercase());
            }
        };
        record(text);
        if text.contains('%') || text.contains('\\') || text.contains('&') {
            // Protect encoded names even inside non-Markdown and malformed text.
            let decoded = decode_name_escapes(text).replace('\\', "");
            record(&decoded);
            if decoded.contains('&') {
                static ENTITY: LazyLock<regex::Regex> = LazyLock::new(|| {
                    regex::Regex::new(r"&#(?:(?:x|X)([a-fA-F0-9]{1,6})|([0-9]{1,7}));?").unwrap()
                });
                let decoded = ENTITY.replace_all(&decoded, |cap: &regex::Captures<'_>| {
                    let code = if let Some(hex) = cap.get(1) {
                        u32::from_str_radix(hex.as_str(), 16).ok()
                    } else {
                        cap[2].parse::<u32>().ok()
                    };
                    code.and_then(char::from_u32)
                        .unwrap_or('\u{fffd}')
                        .to_string()
                });
                record(&decode_name_escapes(&decoded.replace("&period;", ".")));
            }
        }
    }

    fn incomplete(&self) -> String {
        tr_image(self.english,
            "工作区包含不可读文档、链接目录或超出扫描上限，已停止清理。",
            "Scan incomplete due to inaccessible files, linked folders or scan limits. Cleanup stopped.").into()
    }

    pub fn scan(&mut self, stop: &AtomicBool) -> Result<Inventory, String> {
        let mut inventory = Inventory::default();
        let mut stack = vec![self.root.clone()];
        let mut visited = 0;
        let mut bytes_left = MAX_TEXT;
        while let Some(dir) = stack.pop() {
            let own_assets = dir.ends_with(&self.folder) && dir != self.root;
            for entry in fs::read_dir(&dir).map_err(|_| self.incomplete())? {
                if stop.load(Ordering::Acquire) {
                    return Err(tr_image(self.english, "已停止扫描。", "Scan stopped.").into());
                }
                visited += 1;
                if visited > MAX_ENTRIES {
                    return Err(self.incomplete());
                }
                let path = entry.map_err(|_| self.incomplete())?.path();
                let meta = fs::symlink_metadata(&path).map_err(|_| self.incomplete())?;
                if link(&meta) {
                    inventory.skipped_links += 1;
                    continue;
                }
                if meta.is_dir() {
                    if path
                        .file_name()
                        .is_some_and(|s| s == ".git" || s == ARCHIVE)
                    {
                        continue;
                    }
                    stack.push(path);
                    continue;
                }
                if meta.is_file() && is_document(&path) {
                    let limit = bytes_left.min(crate::storage::MAX_DOC_BYTES);
                    if meta.len() > limit {
                        return Err(self.incomplete());
                    }
                    let mut text = String::new();
                    fs::File::open(&path)
                        .and_then(|file| file.take(limit + 1).read_to_string(&mut text))
                        .map_err(|_| self.incomplete())?;
                    if text.len() as u64 > limit || text.contains('\0') {
                        return Err(self.incomplete());
                    }
                    bytes_left -= text.len() as u64;
                    inventory.documents += 1;
                    self.protect(&text);
                }
                if own_assets
                    && meta.is_file()
                    && path
                        .file_name()
                        .and_then(|v| v.to_str())
                        .is_some_and(is_managed_image_name)
                {
                    let rel = path
                        .strip_prefix(&self.root)
                        .map_err(|_| self.incomplete())?;
                    if let Some(item) = Candidate::from_meta(rel.to_owned(), &meta) {
                        inventory.items.push(item);
                    }
                }
            }
        }
        inventory.items.retain(|item| {
            item.path.file_name().is_some_and(|name| {
                !self
                    .protected
                    .contains(&name.to_string_lossy().to_ascii_lowercase())
            })
        });
        inventory.items.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(inventory)
    }

    // Confirmation triggers a second full scan with a fresh set of open drafts.
    // A file must match both the confirmed list and this newly computed list.
    pub fn archive(
        &mut self,
        selected: &[Candidate],
        stop: &AtomicBool,
    ) -> Result<Archive, String> {
        let current = self
            .scan(stop)?
            .items
            .into_iter()
            .map(|c| (c.path.clone(), c))
            .collect::<HashMap<_, _>>();
        let mut archived = Archive {
            dir: self.root.join(ARCHIVE).join(format!(
                "{}-{}",
                chrono::Local::now().format("%Y%m%d-%H%M%S-%f"),
                std::process::id()
            )),
            items: Vec::new(),
            skipped: selected.len(),
        };
        let mut created = false;
        for item in selected {
            if stop.load(Ordering::Acquire) {
                break;
            }
            if current.get(&item.path) != Some(item) {
                continue;
            }
            if !created {
                safe_folder(&self.root, Path::new(ARCHIVE)).map_err(|_| self.incomplete())?;
                fs::create_dir(&archived.dir).map_err(|_| self.incomplete())?;
                created = true;
            }
            if move_no_clobber(&self.root, &archived.dir, item).is_ok() {
                archived.items.push(item.clone());
                archived.skipped -= 1;
            }
        }
        Ok(archived)
    }

    pub fn restore(&self, archive: &Archive, stop: &AtomicBool) -> Result<Archive, String> {
        if archive.dir.parent() != Some(self.root.join(ARCHIVE).as_path()) {
            return Err(self.incomplete());
        }
        let rel = archive
            .dir
            .strip_prefix(&self.root)
            .map_err(|_| self.incomplete())?;
        safe_folder(&self.root, rel).map_err(|_| self.incomplete())?;
        let mut left = archive.clone();
        left.items.retain(|item| {
            stop.load(Ordering::Acquire) || move_no_clobber(&archive.dir, &self.root, item).is_err()
        });
        left.skipped = left.items.len();
        Ok(left)
    }
}

pub(super) fn safe_folder(root: &Path, relative: &Path) -> std::io::Result<PathBuf> {
    let mut path = root.to_owned();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        path.push(name);
        if !path.try_exists()? {
            fs::create_dir(&path)?;
        }
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() || link(&meta) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
    }
    Ok(path)
}

fn move_no_clobber(from: &Path, to: &Path, item: &Candidate) -> std::io::Result<()> {
    let original = from.join(&item.path);
    let parent = item.path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    safe_folder(to, parent)?;
    let meta = fs::symlink_metadata(&original)?;
    if !meta.is_file()
        || link(&meta)
        || !original.canonicalize()?.starts_with(from)
        || Candidate::from_meta(item.path.clone(), &meta).as_ref() != Some(item)
    {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    move_no_replace(&original, &to.join(&item.path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(index: usize) -> String {
        format!("img-20261216-113022-912-991-{index}.png")
    }

    #[test]
    fn hidden_documents_duplicates_encoded_paths_and_unsaved_tabs_are_protected() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::create_dir_all(dir.path().join(".drafts/assets")).unwrap();
        for i in 0..5 {
            fs::write(dir.path().join("assets").join(picture(i)), b"image").unwrap();
        }
        fs::write(dir.path().join(".drafts/assets").join(picture(0)), b"also").unwrap();
        fs::write(dir.path().join("assets/photo.png"), b"user").unwrap();
        fs::write(
            dir.path().join(".drafts/note.MD"),
            format!(
                "Unrelated %FF\n![](../assets/{})\n<img src='assets/{}'>\n{}",
                picture(0).to_ascii_uppercase(),
                picture(1).replace('-', "%2D"),
                picture(2).replace('.', "&#46;")
            ),
        )
        .unwrap();
        let mut scope = Workspace::new(dir.path(), "assets", true).unwrap();
        scope.protect(&picture(3));
        let result = scope.scan(&AtomicBool::new(false)).unwrap();
        assert_eq!(result.documents, 1);
        assert_eq!(result.items.len(), 1);
        assert!(result.items[0].path.ends_with(picture(4)));
    }

    #[test]
    fn svg_references_and_escaped_filenames_in_extensionless_readmes_are_protected() {
        let root = tempfile::tempdir().unwrap();
        let assets = root.path().join("assets");
        fs::create_dir(&assets).unwrap();
        for i in 0..2 {
            fs::write(assets.join(picture(i)), b"content").unwrap();
        }
        fs::write(
            root.path().join("README"),
            picture(0).replace('-', r"\u002d"),
        )
        .unwrap();
        fs::write(
            root.path().join("chart.svg"),
            format!("<svg><image href=\"assets/{}\" /></svg>", picture(1)),
        )
        .unwrap();
        let mut scope = Workspace::new(root.path(), "", true).unwrap();
        let result = scope.scan(&AtomicBool::new(false)).unwrap();
        assert!(result.items.is_empty());
        assert_eq!(result.documents, 2);
    }

    #[test]
    fn confirm_rescans_and_restore_never_overwrites_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        fs::create_dir(&assets).unwrap();
        for i in 0..3 {
            fs::write(assets.join(picture(i)), b"old").unwrap();
        }
        let fresh = || Workspace::new(dir.path(), "assets", true).unwrap();
        let stop = AtomicBool::new(false);
        let original = fresh().scan(&stop).unwrap();
        fs::write(dir.path().join("new.md"), picture(0)).unwrap();
        fs::write(assets.join(picture(1)), b"changed").unwrap();
        let archive = fresh().archive(&original.items, &stop).unwrap();
        assert_eq!(archive.skipped, 2);
        assert_eq!(archive.items.len(), 1);
        assert!(!assets.join(picture(2)).exists());
        assert!(assets.join(picture(0)).exists());
        fs::write(assets.join(picture(2)), b"new").unwrap();
        let remaining = fresh().restore(&archive, &stop).unwrap();
        assert_eq!(remaining.items.len(), 1);
        assert_eq!(fs::read(assets.join(picture(2))).unwrap(), b"new");
        fs::remove_file(assets.join(picture(2))).unwrap();
        assert!(fresh().restore(&remaining, &stop).unwrap().items.is_empty());
        assert_eq!(fs::read(assets.join(picture(2))).unwrap(), b"old");
    }

    #[test]
    fn long_unicode_paths_survive_archive_restore_and_destination_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir
            .path()
            .join("图文资料".repeat(18))
            .join("原稿".repeat(38))
            .join("示例 图片".repeat(15))
            .join("附件".repeat(30))
            .join("插图");
        fs::create_dir_all(&nested).unwrap();
        let source = nested.join(picture(1));
        let duplicate = nested.join(picture(2));
        fs::write(&source, b"source").unwrap();
        fs::write(&duplicate, b"another file").unwrap();
        assert!(move_no_replace(&source, &duplicate).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(&duplicate).unwrap(), b"another file");
        let stop = AtomicBool::new(false);
        let mut workspace = Workspace::new(dir.path(), "插图", true).unwrap();
        let scan = workspace.scan(&stop).unwrap();
        let archive = workspace.archive(&scan.items, &stop).unwrap();
        assert_eq!(archive.items.len(), 2);
        assert!(!source.exists() && !duplicate.exists());
        assert!(workspace.restore(&archive, &stop).unwrap().items.is_empty());
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(&duplicate).unwrap(), b"another file");
    }

    #[test]
    fn incomplete_scan_and_unsafe_paths_block_archiving() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("note.md"), [0xff, 0xfe, 0]).unwrap();
        let mut scope = Workspace::new(dir.path(), "assets", true).unwrap();
        assert!(scope.scan(&AtomicBool::new(false)).is_err());
        assert!(Workspace::new(dir.path(), "../assets", true).is_err());
        assert!(scope.scan(&AtomicBool::new(true)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_in_workspace_are_safely_skipped_without_aborting_scan() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        fs::create_dir(&assets).unwrap();
        fs::write(assets.join(picture(0)), b"unused").unwrap();
        std::os::unix::fs::symlink(dir.path(), assets.join("loop")).unwrap();
        let mut scope = Workspace::new(dir.path(), "assets", true).unwrap();
        let inv = scope.scan(&AtomicBool::new(false)).unwrap();
        assert_eq!(inv.skipped_links, 1);
        assert_eq!(inv.items.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn directory_symlink_check_preserves_regular_asset_scan() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        fs::create_dir(&assets).unwrap();
        fs::write(assets.join(picture(0)), b"unused").unwrap();
        let mut scope = Workspace::new(dir.path(), "assets", true).unwrap();
        let inv = scope.scan(&AtomicBool::new(false)).unwrap();
        assert_eq!(inv.skipped_links, 0);
        assert_eq!(inv.items.len(), 1);
    }
}
