//! Bounded file I/O, atomic guarded writes, conflict detection, and bounded folder scanning.

use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const MAX_DOC_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_TREE_DEPTH: usize = 8;
pub const MAX_TREE_ENTRIES: usize = 2_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSnapshot {
    pub path: PathBuf,
    pub sha256_hex: String,
    pub byte_len: u64,
    pub modified_nanos: u128,
}

#[derive(Clone, Debug)]
pub struct LoadedDocument {
    pub text: String,
    pub snapshot: FileSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    SymlinkRejected(PathBuf),
    TooLarge { path: PathBuf, bytes: u64 },
    InvalidUtf8(PathBuf),
    DestinationExists(PathBuf),
    ExternalConflict(PathBuf),
    Io(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SymlinkRejected(p) => write!(f, "Refused symlink file: {}", p.display()),
            Self::TooLarge { path, bytes } => {
                write!(
                    f,
                    "File exceeds 32 MiB limit ({bytes} bytes): {}",
                    path.display()
                )
            }
            Self::InvalidUtf8(p) => write!(f, "File is not valid UTF-8: {}", p.display()),
            Self::DestinationExists(p) => {
                write!(f, "Destination file already exists: {}", p.display())
            }
            Self::ExternalConflict(p) => write!(
                f,
                "Disk file changed externally since last read/save: {}",
                p.display()
            ),
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
        }
    }
}

impl std::error::Error for StorageError {}

impl From<io::Error> for StorageError {
    fn from(value: io::Error) -> Self {
        Self::Io(value.to_string())
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn modified_nanos(meta: &fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

pub fn display_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
}

pub fn read_markdown_file(path: &Path) -> Result<LoadedDocument, StorageError> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(StorageError::SymlinkRejected(path.to_path_buf()));
    }
    if meta.len() > MAX_DOC_BYTES {
        return Err(StorageError::TooLarge {
            path: path.to_path_buf(),
            bytes: meta.len(),
        });
    }
    let file = File::open(path)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_DOC_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DOC_BYTES {
        return Err(StorageError::TooLarge {
            path: path.to_path_buf(),
            bytes: bytes.len() as u64,
        });
    }
    let mut text =
        String::from_utf8(bytes).map_err(|_| StorageError::InvalidUtf8(path.to_path_buf()))?;
    let snapshot = FileSnapshot {
        path: path.to_path_buf(),
        sha256_hex: sha256_hex(text.as_bytes()),
        byte_len: text.len() as u64,
        modified_nanos: modified_nanos(&meta),
    };
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(LoadedDocument { text, snapshot })
}

fn check_document_size(path: &Path, content: &str) -> Result<(), StorageError> {
    let bytes = content.len() as u64;
    if bytes > MAX_DOC_BYTES {
        return Err(StorageError::TooLarge {
            path: path.to_owned(),
            bytes,
        });
    }
    Ok(())
}

/// Write `content` to `path` via a sibling temp file, verifying against `expected`
/// snapshot so external modifications are never silently overwritten.
pub fn save_markdown_guarded(
    path: &Path,
    content: &str,
    expected: Option<&FileSnapshot>,
) -> Result<FileSnapshot, StorageError> {
    check_document_size(path, content)?;
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(StorageError::SymlinkRejected(path.to_path_buf()));
        }
        if let Some(exp) = expected {
            if meta.len() > MAX_DOC_BYTES {
                return Err(StorageError::ExternalConflict(path.to_owned()));
            }
            let mut digest = Sha256::new();
            io::copy(&mut File::open(path)?.take(MAX_DOC_BYTES + 1), &mut digest)?;
            let current_hash = hex::encode(digest.finalize());
            if current_hash != exp.sha256_hex {
                return Err(StorageError::ExternalConflict(path.to_path_buf()));
            }
        }
    } else if expected.is_some() {
        // File vanished externally -> allow recreating or report conflict?
        // Recreating via atomic temp save is safe if parent exists, but flagging conflict if expected path disappeared prevents surprise.
        return Err(StorageError::ExternalConflict(path.to_path_buf()));
    }

    write_atomic_file(path, content.as_bytes())
}

/// Save-As: refuses to silently overwrite an existing destination (including symlinks)
/// unless caller explicitly confirmed overwrite.
pub fn save_as_new_file(
    path: &Path,
    content: &str,
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    check_document_size(path, content)?;
    if !allow_overwrite && fs::symlink_metadata(path).is_ok() {
        return Err(StorageError::DestinationExists(path.to_path_buf()));
    }
    write_atomic_file(path, content.as_bytes())
}

pub fn write_atomic_file(path: &Path, bytes: &[u8]) -> Result<FileSnapshot, StorageError> {
    write_atomic_bytes(path, bytes)?;
    let meta = fs::metadata(path)?;
    Ok(FileSnapshot {
        path: path.to_path_buf(),
        sha256_hex: sha256_hex(bytes),
        byte_len: bytes.len() as u64,
        modified_nanos: modified_nanos(&meta),
    })
}

/// Recovery and preferences need a durable replacement, but no conflict hash.
pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    use std::sync::atomic::{AtomicU64, Ordering};
    static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document.md");
    let tmp_path = parent.join(format!(".{file_name}.{pid}.{nanos}.{seq}.tmp"));

    let write_res = (|| -> Result<(), StorageError> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(StorageError::Io(err.to_string()));
    }

    Ok(())
}

pub fn unsaved_assets_base_dir() -> PathBuf {
    std::env::temp_dir().join("marktype-unsaved-assets")
}

/// Store a pasted PNG and return both its file path and its Markdown URL.
pub fn save_image_asset(
    doc_path: Option<&Path>,
    assets_subdir: &str,
    png_bytes: &[u8],
) -> Result<(PathBuf, String), StorageError> {
    save_image_with_extension(doc_path, assets_subdir, png_bytes, "png")
}

fn image_extension_allowed(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "webp" | "gif" | "svg")
}

fn write_new_asset(path: &Path, mut bytes: impl Read) -> Result<(), StorageError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|err| {
            if err.kind() == io::ErrorKind::AlreadyExists {
                StorageError::DestinationExists(path.to_owned())
            } else {
                err.into()
            }
        })?;
    if let Err(err) = io::copy(&mut bytes, &mut file).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(err.into());
    }
    Ok(())
}

pub fn save_image_with_extension(
    doc_path: Option<&Path>,
    assets_subdir: &str,
    bytes: &[u8],
    ext: &str,
) -> Result<(PathBuf, String), StorageError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static IMAGE_SEQ: AtomicU64 = AtomicU64::new(1);
    if !image_extension_allowed(ext) {
        return Err(StorageError::Io("Unsupported image extension".into()));
    }
    let base_dir = doc_path
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(unsaved_assets_base_dir);
    let folder_name = sanitize_assets_subdir(assets_subdir);
    let target_dir = base_dir.join(&folder_name);
    fs::create_dir_all(&target_dir)?;

    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let seq = IMAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = format!("img-{ts}-{}-{seq}.{ext}", std::process::id());
    let abs_path = target_dir.join(&file_name);
    write_new_asset(&abs_path, bytes)?;
    let rel = format!("{folder_name}/{file_name}");
    Ok((abs_path, rel))
}

/// Rediscover images produced by MarkType, including after re-opening a file.
/// A document may contain unrelated local image links or examples in code.
fn managed_images(content: &str) -> Vec<String> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    use std::sync::LazyLock;
    static MANAGED: LazyLock<regex::Regex> = LazyLock::new(|| {
        // Prior versions omitted the process ID before the sequence number.
        regex::Regex::new(
            r"^img-[0-9]{8}-[0-9]{6}-[0-9]{3}-[0-9]+(-[0-9]+)?\.(png|jpg|webp|gif|svg)$",
        )
        .expect("valid generated asset name")
    });
    if !content.contains("img-") {
        return Vec::new();
    }
    let mut paths = std::collections::BTreeSet::new();
    let mut remember = |url: &str| {
        let raw = url.trim().split(['?', '#']).next().unwrap_or_default();
        if raw.contains(':') || raw.starts_with('/') {
            return;
        }
        let rel = crate::export::percent_decode_path(raw);
        let path = Path::new(&rel);
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| MANAGED.is_match(n))
        {
            paths.insert(rel.trim_start_matches("./").to_owned());
        }
    };
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES;
    for event in Parser::new_ext(content, options) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => remember(&dest_url),
            Event::Html(html) | Event::InlineHtml(html) => {
                if let Some(attrs) = crate::rich_editor::formats::markdown::parse_html_image(&html)
                    && let Some(src) = attrs.get("src").and_then(serde_json::Value::as_str)
                {
                    remember(src);
                }
            }
            _ => {}
        }
    }
    paths.into_iter().collect()
}

/// Save As uses the previous document directory for a named file. Only a
/// new draft can use the shared temporary directory and its explicit manifest.
pub fn save_document_as(
    path: &Path,
    content: &str,
    previous_path: Option<&Path>,
    draft_assets: &[String],
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    let Some(old) = previous_path else {
        return save_with_draft_assets(
            path,
            content,
            &unsaved_assets_base_dir(),
            draft_assets,
            allow_overwrite,
        );
    };
    if old.parent() == path.parent() {
        return save_as_new_file(path, content, allow_overwrite);
    }
    let base = old
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    save_with_images(
        path,
        content,
        base,
        managed_images(content).iter(),
        allow_overwrite,
    )
}

/// Copy images before committing Markdown. A retry may reuse an identical copy,
/// but never overwrite a different image. Keep draft originals for crash recovery.
pub fn save_with_draft_assets(
    path: &Path,
    content: &str,
    draft_root: &Path,
    assets: &[String],
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    // Unlike the parsed links in a named file, a draft manifest can also
    // contain images the user has since deleted from the Markdown.
    let referenced = assets.iter().filter(|rel| {
        Path::new(rel)
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.starts_with("img-") && content.contains(name))
    });
    save_with_images(path, content, draft_root, referenced, allow_overwrite)
}

fn save_with_images<'a>(
    path: &Path,
    content: &str,
    source_root: &Path,
    assets: impl Iterator<Item = &'a String>,
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    check_document_size(path, content)?;
    if !allow_overwrite && fs::symlink_metadata(path).is_ok() {
        return Err(StorageError::DestinationExists(path.to_owned()));
    }
    let base = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    for rel in assets {
        let relative = Path::new(rel);
        // The manifest may have been deserialized from a recovery journal.
        if relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
            || !relative
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(image_extension_allowed)
            || rel.contains(':')
        {
            return Err(StorageError::Io(format!("Invalid image path: {rel}")));
        }
        let src = source_root.join(relative);
        let canonical = fs::canonicalize(&src)
            .map_err(|err| StorageError::Io(format!("{} · {err}", display_path(&src))))?;
        if !canonical.starts_with(fs::canonicalize(source_root)?) || !canonical.is_file() {
            return Err(StorageError::SymlinkRejected(src));
        }
        fs::create_dir_all(base)?;
        let canonical_base = fs::canonicalize(base)?;
        let mut parent = base.to_owned();
        for component in relative.parent().into_iter().flat_map(Path::components) {
            parent.push(component);
            fs::create_dir_all(&parent)?;
            if !fs::canonicalize(&parent)?.starts_with(&canonical_base) {
                return Err(StorageError::SymlinkRejected(parent));
            }
        }
        let dest = base.join(relative);
        if dest == path {
            return Err(StorageError::DestinationExists(dest));
        }
        match write_new_asset(&dest, File::open(&src)?) {
            Err(StorageError::DestinationExists(_)) => {
                let meta = fs::symlink_metadata(&dest)?;
                if !meta.is_file()
                    || meta.len() != fs::metadata(&src)?.len()
                    || !identical_files(&src, &dest)?
                {
                    return Err(StorageError::DestinationExists(dest));
                }
            }
            other => other?,
        }
    }
    save_as_new_file(path, content, allow_overwrite)
}

/// Repeated Save As may encounter an existing copy of every image. Compare
/// chunks to bound memory usage even for large images referenced by a file.
fn identical_files(left: &Path, right: &Path) -> io::Result<bool> {
    let mut left = File::open(left)?;
    let mut right = File::open(right)?;
    let mut a = [0u8; 8192];
    let mut b = [0u8; 8192];
    loop {
        let n = left.read(&mut a)?;
        if n == 0 {
            return Ok(right.read(&mut b[..1])? == 0);
        }
        right.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
    }
}

fn sanitize_assets_subdir(raw: &str) -> String {
    let parts: Vec<&str> = Path::new(raw.trim())
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => s.to_str().filter(|p| !p.is_empty()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        "assets".to_string()
    } else {
        parts.join("/")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub path: PathBuf,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
}

pub fn scan_workspace_folder(root: &Path) -> Vec<FolderEntry> {
    let mut out = Vec::new();
    scan_recursive(root, 0, &mut out);
    out
}

fn scan_recursive(dir: &Path, depth: usize, out: &mut Vec<FolderEntry>) {
    if depth > MAX_TREE_DEPTH || out.len() >= MAX_TREE_ENTRIES {
        return;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules" | "dist") {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            dirs.push((path, name));
        } else if ft.is_file() && is_markdown_or_text(&path) {
            files.push((path, name));
        }
    }
    dirs.sort_by_key(|a| a.1.to_lowercase());
    files.sort_by_key(|a| a.1.to_lowercase());

    for (path, name) in dirs {
        if out.len() >= MAX_TREE_ENTRIES {
            return;
        }
        let dir_idx = out.len();
        out.push(FolderEntry {
            path: path.clone(),
            name,
            depth,
            is_dir: true,
        });
        scan_recursive(&path, depth + 1, out);
        // Prune empty directories and folders without any editable files.
        if out.len() == dir_idx + 1 {
            out.pop();
        }
    }
    for (path, name) in files {
        if out.len() >= MAX_TREE_ENTRIES {
            return;
        }
        out.push(FolderEntry {
            path,
            name,
            depth,
            is_dir: false,
        });
    }
}

fn is_markdown_or_text(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "mdx" | "txt" | "typ"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_as_migrates_owned_images_after_reopening_but_ignores_examples() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("notes/A.md");
        let copy = root.path().join("copies/B.md");
        let (_, png) = save_image_asset(Some(&original), "my images", b"png").unwrap();
        let (_, svg) = save_image_with_extension(Some(&original), "assets", b"svg", "svg").unwrap();
        let (_, example) = save_image_asset(Some(&original), "assets", b"example").unwrap();
        let md = format!(
            "![a]({})\n\n<img src=\"{svg}\" width=\"50\">\n\n`![skip]({example})`\n\n![unmanaged](img-manual.png)",
            png.replace(' ', "%20")
        );
        save_as_new_file(&original, &md, false).unwrap();
        let loaded = read_markdown_file(&original).unwrap();
        save_document_as(&copy, &loaded.text, Some(&original), &[], false).unwrap();
        let base = copy.parent().unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), md);
        assert_eq!(fs::read(base.join(&png)).unwrap(), b"png");
        assert_eq!(fs::read(base.join(&svg)).unwrap(), b"svg");
        assert!(!base.join(&example).exists());
        fs::write(base.join(&svg), b"xxx").unwrap();
        assert!(matches!(
            save_document_as(&copy, &format!("{md}\nchanged"), Some(&original), &[], true),
            Err(StorageError::DestinationExists(_))
        ));
        assert_eq!(fs::read_to_string(&copy).unwrap(), md);
        assert_eq!(fs::read(base.join(&svg)).unwrap(), b"xxx");
    }

    #[test]
    fn missing_managed_image_is_reported_before_overwriting_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("A.md");
        let destination = dir.path().join("target/B.md");
        let (source, rel) = save_image_asset(Some(&original), "images", b"png").unwrap();
        fs::remove_file(&source).unwrap();
        save_as_new_file(&destination, "existing", false).unwrap();
        let error = save_document_as(
            &destination,
            &format!("![img]({rel})"),
            Some(&original),
            &[],
            true,
        )
        .unwrap_err();
        let message = error.to_string().replace('\\', "/");
        assert!(message.contains(&display_path(&source).replace('\\', "/")));
        assert_eq!(fs::read_to_string(destination).unwrap(), "existing");
    }

    #[test]
    fn first_save_copies_only_referenced_draft_images_and_allows_retry() {
        let draft = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let draft_doc = draft.path().join("draft.md");
        let (_, png) = save_image_asset(Some(&draft_doc), "images", b"one").unwrap();
        let (_, svg) =
            save_image_with_extension(Some(&draft_doc), "assets/icons", b"two", "svg").unwrap();
        let (_, unused) = save_image_asset(Some(&draft_doc), "images", b"three").unwrap();
        let assets = vec![png.clone(), svg.clone(), unused.clone()];
        let md = format!("![one]({png})\n<img src=\"{svg}\" width=\"120\">");
        let path = dest.path().join("new.md");
        fs::write(&path, "original").unwrap();
        let conflict = dest.path().join(&svg);
        fs::create_dir_all(conflict.parent().unwrap()).unwrap();
        fs::write(&conflict, "existing").unwrap();
        assert!(matches!(
            save_with_draft_assets(&path, &md, draft.path(), &assets, true),
            Err(StorageError::DestinationExists(_))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        assert_eq!(fs::read_to_string(&conflict).unwrap(), "existing");
        fs::remove_file(&conflict).unwrap();
        save_with_draft_assets(&path, &md, draft.path(), &assets, true).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), md);
        assert_eq!(fs::read(dest.path().join(&png)).unwrap(), b"one");
        assert_eq!(fs::read(&conflict).unwrap(), b"two");
        assert!(draft.path().join(&png).exists());
        assert!(!dest.path().join(unused).exists());
    }

    #[test]
    fn missing_or_escaping_draft_image_prevents_commit() {
        let draft = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let path = dest.path().join("doc.md");
        for rel in ["assets/img-missing.png", "../img-private.png"] {
            let md = format!("![image]({rel})");
            assert!(
                save_with_draft_assets(&path, &md, draft.path(), &[rel.to_owned()], true).is_err()
            );
            assert!(!path.exists());
        }
    }

    #[test]
    fn guarded_save_hashes_original_bytes_with_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bom.md");
        let raw = "\u{feff}中文\r\n";
        fs::write(&path, raw).unwrap();
        let loaded = read_markdown_file(&path).unwrap();
        assert_eq!(loaded.text, "中文\r\n");
        assert_eq!(loaded.snapshot.sha256_hex, sha256_hex(raw.as_bytes()));
        assert_eq!(loaded.snapshot.byte_len, raw.len() as u64);
        save_markdown_guarded(&path, "changed", Some(&loaded.snapshot)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "changed");
    }

    #[test]
    fn guarded_save_detects_external_modification() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let snap1 = write_atomic_file(&path, b"# v1").unwrap();
        // Simulate external process editing the file
        fs::write(&path, "# external edit").unwrap();
        let err = save_markdown_guarded(&path, "# local edit", Some(&snap1)).unwrap_err();
        assert!(matches!(err, StorageError::ExternalConflict(_)));
        // Original external content remains intact
        assert_eq!(fs::read_to_string(&path).unwrap(), "# external edit");
    }

    #[test]
    fn save_as_refuses_to_overwrite_existing_file_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("existing.md");
        fs::write(&path, "keep me").unwrap();
        let err = save_as_new_file(&path, "overwrite", false).unwrap_err();
        assert!(matches!(err, StorageError::DestinationExists(_)));
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep me");
    }

    #[test]
    fn bounded_folder_scan_filters_git_and_non_markdown() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/HEAD"), "ref").unwrap();
        fs::write(dir.path().join("a.md"), "# A").unwrap();
        fs::write(dir.path().join("b.bin"), [0u8, 1, 2]).unwrap();
        let entries = scan_workspace_folder(dir.path());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a.md");
    }

    #[test]
    fn bounded_folder_scan_prunes_empty_and_non_markdown_subdirs() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("empty_dir")).unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::write(dir.path().join("assets/logo.png"), [0u8, 1, 2]).unwrap();
        fs::create_dir_all(dir.path().join("docs/nested")).unwrap();
        fs::write(dir.path().join("docs/nested/guide.md"), "# Guide").unwrap();

        let entries = scan_workspace_folder(dir.path());
        let names: Vec<(&str, bool, usize)> = entries
            .iter()
            .map(|e| (e.name.as_str(), e.is_dir, e.depth))
            .collect();
        assert_eq!(
            names,
            vec![
                ("docs", true, 0),
                ("nested", true, 1),
                ("guide.md", false, 2),
            ]
        );
    }

    #[test]
    fn save_image_asset_sanitizes_traversal_subdir() {
        let dir = tempfile::tempdir().unwrap();
        let doc_path = dir.path().join("note.md");
        let (path, rel) =
            save_image_asset(Some(&doc_path), "../../evil\\assets", &[1, 2, 3, 4]).unwrap();
        assert!(path.starts_with(dir.path()));
        assert!(rel.starts_with("evil/assets/"));
        assert!(!rel.contains(".."));

        let (path2, rel2) = save_image_asset(Some(&doc_path), "../..", &[5, 6]).unwrap();
        assert!(path2.starts_with(dir.path().join("assets")));
        assert!(rel2.starts_with("assets/"));
    }
}
