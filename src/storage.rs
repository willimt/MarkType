//! Bounded file I/O, atomic guarded writes, conflict detection, and bounded folder scanning.

use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const MAX_DOC_BYTES: u64 = 32 * 1024 * 1024;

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

/// Verify the snapshot after staging the replacement, under the same
/// interprocess lock as the rename. Other editors need not honor our lock.
pub fn save_markdown_guarded(
    path: &Path,
    content: &str,
    expected: Option<&FileSnapshot>,
) -> Result<FileSnapshot, StorageError> {
    check_document_size(path, content)?;
    commit_file(path, content.as_bytes(), || {
        let Some(exp) = expected else {
            return if path.try_exists()? {
                Err(StorageError::ExternalConflict(path.to_owned()))
            } else {
                Ok(())
            };
        };
        let mut digest = Sha256::new();
        let file = File::open(path).map_err(|err| {
            if err.kind() == io::ErrorKind::NotFound {
                StorageError::ExternalConflict(path.to_owned())
            } else {
                err.into()
            }
        })?;
        let size = io::copy(&mut file.take(MAX_DOC_BYTES + 1), &mut digest)?;
        if size > MAX_DOC_BYTES || hex::encode(digest.finalize()) != exp.sha256_hex {
            return Err(StorageError::ExternalConflict(path.to_owned()));
        }
        Ok(())
    })
}

/// Save-As: refuses to silently overwrite an existing destination (including symlinks)
/// unless caller explicitly confirmed overwrite.
pub fn save_as_new_file(
    path: &Path,
    content: &str,
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    check_document_size(path, content)?;
    commit_file(path, content.as_bytes(), || {
        if !allow_overwrite && path.try_exists()? {
            return Err(StorageError::DestinationExists(path.to_owned()));
        }
        Ok(())
    })
}

pub fn write_atomic_file(path: &Path, bytes: &[u8]) -> Result<FileSnapshot, StorageError> {
    commit_file(path, bytes, || Ok(()))
}

/// Lock a stable sidecar, not the file that an atomic rename replaces. A
/// bounded set of stripes avoids leaving lock files in document folders.
fn document_lock_file(path: &Path) -> io::Result<File> {
    let parent = document_parent(path);
    let canonical = fs::canonicalize(parent)?.join(path.file_name().unwrap_or_default());
    #[cfg(windows)]
    let canonical = PathBuf::from(canonical.to_string_lossy().to_lowercase());
    let stripe = Sha256::digest(canonical.as_os_str().as_encoded_bytes())[0];
    let dir = std::env::temp_dir().join("marktype-document-locks");
    fs::create_dir_all(&dir)?;
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(format!("{stripe:02x}.lock")))
}

fn lock_destination(path: &Path) -> Result<File, StorageError> {
    let guard = document_lock_file(path)?;
    guard.lock()?;
    if path.is_symlink() {
        return Err(StorageError::SymlinkRejected(path.to_owned()));
    }
    Ok(guard)
}

fn commit_file(
    path: &Path,
    bytes: &[u8],
    verify: impl FnOnce() -> Result<(), StorageError>,
) -> Result<FileSnapshot, StorageError> {
    let hash = sha256_hex(bytes);
    stage_and_commit(path, bytes, |tmp, _| {
        let _guard = lock_destination(path)?;
        verify()?;
        fs::rename(tmp, path)?;
        Ok(FileSnapshot {
            path: path.to_owned(),
            sha256_hex: hash,
            byte_len: bytes.len() as u64,
            modified_nanos: modified_nanos(&fs::metadata(path)?),
        })
    })
}

/// Recovery and preferences need a durable replacement, but no conflict hash.
pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    stage_and_commit(path, bytes, |tmp, _| Ok(fs::rename(tmp, path)?))
}

/// Stage large exports on the destination volume without buffering them in memory.
pub(crate) fn copy_atomic_file(
    path: &Path,
    source: impl Read,
    expected_len: u64,
) -> Result<(), StorageError> {
    copy_atomic_checked(path, source, expected_len, || false)
}

pub(crate) fn copy_atomic_checked(
    path: &Path,
    source: impl Read,
    expected_len: u64,
    cancelled: impl FnOnce() -> bool,
) -> Result<(), StorageError> {
    stage_and_commit(path, source, |tmp, written| {
        if written != expected_len {
            return Err(StorageError::Io("Export size changed during copy".into()));
        }
        let _guard = lock_destination(path)?;
        if cancelled() {
            return Err(StorageError::Io("Export cancelled".into()));
        }
        Ok(fs::rename(tmp, path)?)
    })
}

fn stage_and_commit<T>(
    path: &Path,
    mut source: impl Read,
    commit: impl FnOnce(&Path, u64) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let parent = document_parent(path);
    fs::create_dir_all(parent)?;

    use std::sync::atomic::{AtomicU64, Ordering};
    static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    // The destination name may already use the entire filesystem component
    // limit. Keep the staging name short and in the same directory.
    let tmp_path = parent.join(format!(".marktype-{pid}-{nanos}-{seq}.tmp"));

    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    let result = (|| {
        let written = io::copy(&mut source, &mut f)?;
        f.sync_all()?;
        drop(f);
        commit(&tmp_path, written)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

pub fn unsaved_assets_base_dir() -> PathBuf {
    recovery_assets_dir(&crate::session::default_app_data_dir())
}

pub(crate) fn recovery_assets_dir(base: &Path) -> PathBuf {
    base.join("recovery").join("draft-images")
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
    let base_dir = doc_path
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(unsaved_assets_base_dir);
    save_image_in(&base_dir, assets_subdir, bytes, ext)
}

pub(crate) fn save_image_in(
    base_dir: &Path,
    assets_subdir: &str,
    bytes: &[u8],
    ext: &str,
) -> Result<(PathBuf, String), StorageError> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static IMAGE_SEQ: AtomicU64 = AtomicU64::new(1);
    if !image_extension_allowed(ext) {
        return Err(StorageError::Io("Unsupported image extension".into()));
    }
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

pub(crate) fn is_managed_image_name(name: &str) -> bool {
    use std::sync::LazyLock;
    static MANAGED: LazyLock<regex::Regex> = LazyLock::new(|| {
        // Prior versions omitted the process ID before the sequence number.
        regex::Regex::new(
            r"^img-[0-9]{8}-[0-9]{6}-[0-9]{3}-[0-9]+(-[0-9]+)?\.(png|jpg|webp|gif|svg)$",
        )
        .expect("valid generated asset name")
    });
    MANAGED.is_match(name)
}

/// Rediscover images produced by MarkType, including after re-opening a file.
/// A document may contain unrelated local image links or examples in code.
fn managed_images(content: &str) -> Vec<String> {
    use crate::export::raw_html::{HtmlNode, coalesce_html, parse_html_fragment};
    use pulldown_cmark::{Event, Options, Parser, Tag};

    // The editor may resize only standalone images. Save As also needs
    // images in captions, tables or a row of images in one HTML block.
    fn html_images(nodes: &[HtmlNode], remember: &mut impl FnMut(&str)) {
        for node in nodes {
            let HtmlNode::Element(el) = node else {
                continue;
            };
            if el.tag == "img"
                && let Some(src) = el.attr("src")
            {
                remember(src);
            }
            html_images(&el.children, remember);
        }
    }

    if !content.contains("img-") {
        return Vec::new();
    }
    let mut paths = std::collections::BTreeSet::new();
    let mut remember = |url: &str| {
        let rel = crate::export::decode_image_path(url.trim());
        if rel.contains(':') || Path::new(&rel).has_root() {
            return;
        }
        let path = Path::new(&rel);
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_managed_image_name)
        {
            paths.insert(rel.trim_start_matches("./").to_owned());
        }
    };
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES;
    for (event, _) in coalesce_html(Parser::new_ext(content, options)) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => remember(&dest_url),
            Event::Html(html) | Event::InlineHtml(html) if html.contains("img-") => {
                html_images(&parse_html_fragment(&html), &mut remember);
            }
            _ => {}
        }
    }
    paths.into_iter().collect()
}

/// Save As copies managed images from the current document, or from
/// recovery storage if a previously undone draft image has reappeared.
pub fn save_document_as(
    path: &Path,
    content: &str,
    previous_path: Option<&Path>,
    draft_assets: &[String],
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    save_document_as_in(
        path,
        content,
        previous_path,
        &unsaved_assets_base_dir(),
        draft_assets,
        allow_overwrite,
    )
}

pub(crate) fn save_document_as_in(
    path: &Path,
    content: &str,
    previous_path: Option<&Path>,
    draft_root: &Path,
    draft_assets: &[String],
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    check_document_size(path, content)?;
    if !allow_overwrite && fs::symlink_metadata(path).is_ok() {
        return Err(StorageError::DestinationExists(path.to_owned()));
    }
    let base = document_parent(path);
    copy_pending_images(path, content, draft_root, draft_assets)?;
    if let Some(old) = previous_path {
        if document_parent(old) != base {
            for rel in managed_images(content) {
                if !draft_assets.contains(&rel) {
                    copy_image(document_parent(old), base, &rel, Some(path))?;
                }
            }
        }
    } else {
        // A Markdown cut/paste between drafts carries the link, not the
        // originating tab's manifest. Both tabs render from this same root.
        for rel in managed_images(content) {
            if !draft_assets.contains(&rel)
                && valid_image_path(&rel)
                && draft_root.join(&rel).is_file()
            {
                copy_image(draft_root, base, &rel, Some(path))?;
            }
        }
    }
    save_as_new_file(path, content, allow_overwrite)
}

pub fn save_with_draft_assets(
    path: &Path,
    content: &str,
    draft_root: &Path,
    assets: &[String],
    allow_overwrite: bool,
) -> Result<FileSnapshot, StorageError> {
    save_document_as_in(path, content, None, draft_root, assets, allow_overwrite)
}

pub fn save_named_document(
    path: &Path,
    content: &str,
    expected: Option<&FileSnapshot>,
    draft_root: &Path,
    assets: &[String],
) -> Result<FileSnapshot, StorageError> {
    check_document_size(path, content)?;
    copy_pending_images(path, content, draft_root, assets)?;
    save_markdown_guarded(path, content, expected)
}

fn document_parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Only retire entries that were copied successfully. Undo history can still
/// restore the others after the first Save As has changed the tab's base.
pub(crate) fn draft_image_referenced(content: &str, rel: &str) -> bool {
    Path::new(rel)
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|name| name.starts_with("img-") && content.contains(name))
}

fn copy_pending_images(
    path: &Path,
    content: &str,
    draft_root: &Path,
    assets: &[String],
) -> Result<(), StorageError> {
    for rel in assets {
        if draft_image_referenced(content, rel) {
            copy_image(draft_root, document_parent(path), rel, Some(path))?;
        }
    }
    Ok(())
}

fn valid_image_path(rel: &str) -> bool {
    let relative = Path::new(rel);
    !rel.contains(':')
        && relative
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        && relative
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(image_extension_allowed)
}

/// Older sessions stored attachments only in TEMP. Copy them without moving
/// the original, so a failed migration or checkpoint is safe to retry.
pub(crate) fn restore_draft_images(
    content: &str,
    unnamed: bool,
    assets: &mut Vec<String>,
    legacy: &Path,
    durable: &Path,
    warnings: &mut Vec<String>,
) {
    if unnamed {
        for rel in managed_images(content) {
            if valid_image_path(&rel)
                && !assets.contains(&rel)
                && (legacy.join(&rel).is_file() || durable.join(&rel).is_file())
            {
                assets.push(rel);
            }
        }
    }
    for rel in assets.iter() {
        if !draft_image_referenced(content, rel) {
            continue;
        }
        if valid_image_path(rel) && durable.join(rel).is_file() {
            continue;
        }
        if let Err(err) = copy_image(legacy, durable, rel, None) {
            warnings.push(err.to_string());
        }
    }
}

/// Never replace an unrelated destination or follow a path out of the
/// source or target directory, including for deserialized draft manifests.
fn copy_image(
    source_root: &Path,
    base: &Path,
    rel: &str,
    reserved: Option<&Path>,
) -> Result<(), StorageError> {
    if !valid_image_path(rel) {
        return Err(StorageError::Io(format!("Invalid image path: {rel}")));
    }
    let relative = Path::new(rel);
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
    if Some(dest.as_path()) == reserved {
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
    Ok(())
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
    scan_workspace(root, || false).entries
}

#[derive(Default)]
pub(crate) struct WorkspaceScan {
    pub entries: Vec<FolderEntry>,
    pub unreadable: usize,
}

/// Build the full file index. Pagination belongs to the sidebar. An explicit
/// stack keeps deep trees safe, and canonical identities break junction loops.
pub(crate) fn scan_workspace(root: &Path, cancelled: impl Fn() -> bool) -> WorkspaceScan {
    enum Visit {
        Directory(PathBuf, usize),
        Prune(usize),
    }
    let mut stack = vec![Visit::Directory(root.to_owned(), 0)];
    let mut seen = std::collections::HashSet::new();
    let mut result = WorkspaceScan::default();
    while let Some(step) = stack.pop() {
        if cancelled() {
            break;
        }
        let (dir, depth) = match step {
            Visit::Prune(index) => {
                if result.entries.len() == index + 1 {
                    result.entries.pop();
                }
                continue;
            }
            Visit::Directory(dir, depth) => (dir, depth),
        };
        let Ok(canonical) = fs::canonicalize(&dir) else {
            result.unreadable += 1;
            continue;
        };
        if !seen.insert(canonical) {
            continue;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            result.unreadable += 1;
            continue;
        };
        if depth > 0 {
            stack.push(Visit::Prune(result.entries.len()));
            result.entries.push(FolderEntry {
                name: dir
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                path: dir,
                depth: depth - 1,
                is_dir: true,
            });
        }
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in read_dir {
            if cancelled() {
                return result;
            }
            let Ok(entry) = entry else {
                result.unreadable += 1;
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules" | "dist")
            {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                result.unreadable += 1;
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                dirs.push((name.to_lowercase(), path));
            } else if ft.is_file() && is_markdown_or_text(&path) {
                files.push(FolderEntry {
                    path,
                    name,
                    depth,
                    is_dir: false,
                });
            }
        }
        files.sort_by_cached_key(|e| e.name.to_lowercase());
        result.entries.extend(files);
        dirs.sort_by(|a, b| a.0.cmp(&b.0));
        stack.extend(
            dirs.into_iter()
                .rev()
                .map(|(_, path)| Visit::Directory(path, depth + 1)),
        );
    }
    result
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
    fn interrupted_and_short_copies_leave_the_destination_and_no_staging_file() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("read interrupted"))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.pdf");
        fs::write(&path, "previous").unwrap();
        let partial = b"partial".as_slice();
        assert!(copy_atomic_file(&path, partial.chain(Broken), 100).is_err());
        assert!(copy_atomic_file(&path, partial, 100).is_err());
        assert!(copy_atomic_checked(&path, partial, partial.len() as u64, || true).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn atomic_saves_accept_long_valid_document_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{}.md", "a".repeat(230)));
        fs::write(&path, "opening text").unwrap();
        let original = read_markdown_file(&path).unwrap().snapshot;
        let updated = save_markdown_guarded(&path, "changed", Some(&original)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "changed");
        assert_eq!(updated.path, path);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn competing_writers_recheck_the_snapshot_inside_the_commit_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("race.md");
        let mut original = write_atomic_file(&path, b"before").unwrap();
        // A second handle must see the lock even through a path alias. The
        // verifier runs after staging, with the sidecar held until rename.
        commit_file(&path, b"base", || {
            let other = document_lock_file(&dir.path().join("./race.md"))?;
            assert!(matches!(
                other.try_lock(),
                Err(fs::TryLockError::WouldBlock)
            ));
            Ok(())
        })
        .unwrap();
        assert!(matches!(
            save_markdown_guarded(&path, "stale", Some(&original)),
            Err(StorageError::ExternalConflict(_))
        ));
        original = read_markdown_file(&path).unwrap().snapshot;
        let start = std::sync::Barrier::new(2);
        let [a, b] = std::thread::scope(|scope| {
            let save = |ch: &str| {
                let content = ch.repeat(2 * 1024 * 1024);
                start.wait();
                save_markdown_guarded(&path, &content, Some(&original))
            };
            let jobs = ["A", "B"].map(|ch| scope.spawn(move || save(ch)));
            jobs.map(|job| job.join().unwrap())
        });
        let winner = match (a, b) {
            (Ok(snapshot), Err(StorageError::ExternalConflict(_)))
            | (Err(StorageError::ExternalConflict(_)), Ok(snapshot)) => snapshot,
            results => panic!("expected one writer and one conflict, got {results:?}"),
        };
        assert_eq!(read_markdown_file(&path).unwrap().snapshot, winner);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn redo_after_first_save_copies_the_restored_image_before_markdown() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let path = target.path().join("note.md");
        let (_, rel) = save_image_in(source.path(), "assets", b"shot", "png").unwrap();
        let mut pending = vec![rel.clone()];
        let mut doc = crate::prose_engine::ProseEngine::from_markdown("text");
        assert!(doc.insert_image(&rel, "shot"));
        assert!(doc.undo());
        let before = doc.to_markdown();
        let snapshot =
            save_with_draft_assets(&path, &before, source.path(), &pending, false).unwrap();
        pending.retain(|rel| !draft_image_referenced(&before, rel));
        assert!(!target.path().join(&rel).exists());
        assert!(doc.redo());
        let after = doc.to_markdown();
        assert!(after.contains(&rel));
        save_named_document(&path, &after, Some(&snapshot), source.path(), &pending).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), after);
        assert_eq!(fs::read(target.path().join(&rel)).unwrap(), b"shot");
    }

    #[test]
    fn markdown_cut_between_drafts_carries_the_referenced_image_to_first_save() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let (_, rel) = save_image_in(source.path(), "assets", b"shot", "png").unwrap();
        let mut first = crate::prose_engine::ProseEngine::from_markdown("");
        assert!(first.insert_image(&rel, "shot"));
        let clipboard = first.block_markdown_at(0).unwrap();
        assert!(first.delete_block_at(0));
        let mut second = crate::prose_engine::ProseEngine::from_markdown("");
        assert!(second.paste_text(&clipboard));
        let text = second.to_markdown();
        let path = target.path().join("B.md");
        save_with_draft_assets(&path, &text, source.path(), &[], false).unwrap();
        assert_eq!(fs::read(target.path().join(&rel)).unwrap(), b"shot");
    }

    #[test]
    fn legacy_draft_images_survive_temp_cleanup_and_missing_ones_warn() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let durable = recovery_assets_dir(target.path());
        let (_, rel) = save_image_in(source.path(), "assets", b"shot", "png").unwrap();
        let mut assets = vec!["assets/img-missing.png".to_string()];
        let doc = format!("![ok]({rel})\n\n![missing]({})", assets[0]);
        let mut warnings = Vec::new();
        restore_draft_images(
            &doc,
            true,
            &mut assets,
            source.path(),
            &durable,
            &mut warnings,
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("img-missing.png"));
        assert!(source.path().join(&rel).exists());
        assert!(assets.contains(&rel));
        source.close().unwrap();
        let path = target.path().join("notes/note.md");
        save_with_draft_assets(&path, &format!("![ok]({rel})"), &durable, &assets, false).unwrap();
        assert_eq!(
            fs::read(path.parent().unwrap().join(&rel)).unwrap(),
            b"shot"
        );
    }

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
    fn save_as_copies_all_managed_images_in_mixed_html() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("notes/A.md");
        let copy = root.path().join("copies/B.md");
        let (_, a) = save_image_asset(Some(&original), "my images", b"first").unwrap();
        let (_, b) = save_image_asset(Some(&original), "assets", b"second").unwrap();
        let (_, hidden) = save_image_asset(Some(&original), "assets", b"hidden").unwrap();
        let md = format!(
            "<div>对比 <img src=\"{}\"><span><img\n src=\"{b}\"></span></div>\n\n\
             <!--\n<img src=\"{hidden}\">\n-->\n",
            crate::export::encode_url_path(&a),
        );
        save_as_new_file(&original, &md, false).unwrap();
        let loaded = read_markdown_file(&original).unwrap();
        save_document_as(&copy, &loaded.text, Some(&original), &[], false).unwrap();
        let base = copy.parent().unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), md);
        assert_eq!(fs::read(base.join(&a)).unwrap(), b"first");
        assert_eq!(fs::read(base.join(&b)).unwrap(), b"second");
        assert!(!base.join(&hidden).exists());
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
    fn workspace_index_includes_root_and_deep_files_beyond_the_first_page() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let docs = root.join("docs");
        let deep = docs.join("1/2/3/4/5/6/7/8/9");
        fs::create_dir_all(&deep).unwrap();
        fs::write(root.join("README.md"), "").unwrap();
        fs::write(deep.join("last.md"), "").unwrap();
        for i in 0..2000 {
            fs::write(docs.join(format!("{i}.md")), "").unwrap();
        }
        let result = scan_workspace(root, || false);
        assert_eq!(result.unreadable, 0);
        assert_eq!(result.entries[0].name, "README.md");
        assert_eq!(result.entries.iter().filter(|e| !e.is_dir).count(), 2002);
        assert!(
            result
                .entries
                .iter()
                .any(|e| e.name == "last.md" && e.depth == 10)
        );
        assert!(scan_workspace(root, || true).entries.is_empty());
        assert_eq!(
            scan_workspace(&root.join("missing"), || false).unreadable,
            1
        );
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
