use super::{
    Document, MAX_CHAPTERS, MAX_MARKS, cancelled_message, fragment_slug,
    network::Web,
    scan::{Scan, count_urls, scan},
    text, web_url,
};
use crate::{
    desktop::media::{MAX_IMAGE_BYTES, MediaFormat},
    export::{
        decode_image_path,
        typst::{
            compiler::{heading_slug, markdown_options},
            frontmatter::strip_frontmatter,
        },
    },
    preferences::workspace_path_key,
    storage::{self, MAX_DOC_BYTES},
};
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use tempfile::TempDir;

const MAX_ASSETS: usize = 2048;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;

pub(crate) struct MergedDocument {
    pub(crate) source: Arc<str>,
    pub(crate) directory: TempDir,
    pub(crate) inputs: Vec<PathBuf>,
    pub(crate) chapters: usize,
    pub(crate) warnings: Vec<String>,
}

pub(crate) struct BundleReport {
    pub(crate) images: usize,
    pub(crate) warnings: Vec<String>,
}

#[derive(Clone)]
enum StageError {
    Missing(String),
    Failed(String),
}

impl From<String> for StageError {
    fn from(reason: String) -> Self {
        Self::Missing(reason)
    }
}

pub(crate) fn ascii_stem(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty()
        || matches!(
            trimmed.as_str(),
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
    {
        None
    } else {
        Some(trimmed)
    }
}

pub(crate) fn bundle_markdown_name(path: Option<&Path>) -> String {
    if let Some(stem) = path
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .and_then(ascii_stem)
    {
        format!("{stem}.md")
    } else {
        "document.md".to_owned()
    }
}

struct Assets<'a> {
    dir: TempDir,
    files: BTreeSet<String>,
    by_digest: HashMap<String, String>,
    sent: usize,
    resolved: HashMap<PathBuf, String>,
    remote: HashMap<String, Result<String, StageError>>,
    web: Option<Web>,
    warnings: Vec<String>,
    english: bool,
    cancelled: &'a dyn Fn() -> bool,
}

fn io_error(english: bool, err: impl std::fmt::Display) -> String {
    if english {
        format!("Could not write the export. Check space and permissions. {err}")
    } else {
        format!("写入导出文件失败，请检查磁盘空间和写入权限。{err}")
    }
}

impl<'a> Assets<'a> {
    fn new(download: bool, english: bool, cancelled: &'a dyn Fn() -> bool) -> Result<Self, String> {
        let dir = tempfile::Builder::new()
            .prefix("marktype-publish-")
            .tempdir()
            .map_err(|e| io_error(english, e))?;
        fs::create_dir(dir.path().join("assets")).map_err(|e| io_error(english, e))?;
        Ok(Self {
            dir,
            files: BTreeSet::new(),
            by_digest: HashMap::new(),
            sent: 0,
            resolved: HashMap::new(),
            remote: HashMap::new(),
            web: download.then(|| Web::new(english)),
            warnings: Vec::new(),
            english,
            cancelled,
        })
    }

    fn stage(&mut self, bytes: Vec<u8>, hint: Option<&str>) -> Result<String, StageError> {
        let format = MediaFormat::sniff(&bytes, None).ok_or_else(|| {
            text(
                self.english,
                "无法识别图片格式",
                "Unrecognized image format",
            )
        })?;
        let digest = storage::sha256_hex(&bytes);
        if let Some(existing) = self.by_digest.get(&digest) {
            return Ok(existing.clone());
        }
        let ext = format.extension();
        let file = if let Some(stem) = hint.and_then(ascii_stem) {
            let candidate = format!("assets/{stem}-{}.{ext}", &digest[..8]);
            if self.files.contains(&candidate) {
                format!("assets/{digest}.{ext}")
            } else {
                candidate
            }
        } else {
            format!("assets/{digest}.{ext}")
        };
        if !self.files.contains(&file) {
            if self.files.len() >= MAX_ASSETS || self.sent + bytes.len() > MAX_TOTAL_BYTES {
                return Err(StageError::Failed(text(
                    self.english,
                    "图片总量超过 2,048 张或 256 MiB",
                    "Image limit reached (2,048 images or 256 MiB)",
                )));
            }
            fs::write(self.dir.path().join(&file), &bytes)
                .map_err(|e| StageError::Failed(io_error(self.english, e)))?;
            self.files.insert(file.clone());
            self.sent += bytes.len();
        }
        self.by_digest.insert(digest, file.clone());
        Ok(file)
    }

    fn stage_url(&mut self, doc: &Document, url: &str) -> Result<String, StageError> {
        let en = self.english;
        if web_url(url) {
            if let Some(value) = self.remote.get(url) {
                return value.clone();
            }
            let web = self
                .web
                .as_mut()
                .ok_or_else(|| text(en, "远程图片保留原链接", "Remote image kept as a link"))?;
            let remote_hint = url
                .split(['?', '#'])
                .next()
                .and_then(|s| s.rsplit('/').next())
                .and_then(|seg| seg.rsplit_once('.').map(|(stem, _)| stem).or(Some(seg)))
                .filter(|s| !s.is_empty());
            let result = web
                .fetch(url, true, self.cancelled)
                .map_err(StageError::Missing)
                .and_then(|bytes| self.stage(bytes, remote_hint));
            self.remote.insert(url.to_owned(), result.clone());
            return result;
        }
        let missing = || {
            text(
                en,
                "图片丢失或不在文稿目录内",
                "Image missing or outside the document folder",
            )
        };
        let path = doc.local_path(url, true).ok_or_else(missing)?;
        if let Some(name) = self.resolved.get(&path) {
            return Ok(name.clone());
        }
        let file = File::open(&path).map_err(|_| missing())?;
        let mut bytes = Vec::new();
        file.take(MAX_IMAGE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| missing())?;
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(text(en, "图片超过 20 MiB", "Image exceeds 20 MiB").into());
        }
        let local_hint = path.file_stem().and_then(|s| s.to_str());
        let file = self.stage(bytes, local_hint)?;
        self.resolved.insert(path, file.clone());
        Ok(file)
    }

    fn rewrite(&mut self, doc: &Document, marks: &mut Scan) -> Result<(), String> {
        let en = self.english;
        let mut replacements = HashMap::new();
        let mut seen = std::collections::HashSet::new();
        for r in marks.references.iter().filter(|r| r.image) {
            if (self.cancelled)() {
                return Err(cancelled_message(en));
            }
            let url = r.url.trim();
            if url.starts_with("data:image/") {
                continue;
            }
            if r.target.is_none() {
                self.warnings.push(format!(
                    "{} · {}",
                    doc.title,
                    text(en, "图片地址未改写", "Image URL could not be rewritten")
                ));
                continue;
            }
            if !seen.insert(url) {
                continue;
            }
            match self.stage_url(doc, url) {
                Ok(name) => {
                    replacements.insert(url, name);
                }
                Err(StageError::Failed(error)) => return Err(error),
                Err(StageError::Missing(err)) => {
                    // Never expose remote credentials or query strings in reports.
                    let label = if web_url(url) {
                        url::Url::parse(url)
                            .ok()
                            .and_then(|u| u.host_str().map(str::to_owned))
                            .unwrap_or_default()
                    } else {
                        url.split(['?', '#'])
                            .next()
                            .unwrap_or_default()
                            .chars()
                            .take(70)
                            .collect()
                    };
                    self.warnings
                        .push(format!("{} · {label} · {err}", doc.title));
                }
            }
        }
        // Click-to-enlarge links can use percent encoding while the image
        // itself uses an angle-bracketed path containing literal spaces.
        let local: HashMap<_, _> = replacements
            .iter()
            .filter(|(url, _)| !web_url(url))
            .map(|(url, name)| (decode_image_path(url), name))
            .collect();
        for r in &marks.references {
            let url = r.url.trim();
            if let Some(target) = &r.target
                && let Some(name) = replacements.get(url).or_else(|| {
                    if r.image || web_url(url) || local.is_empty() {
                        return None;
                    }
                    local.get(&decode_image_path(url)).copied()
                })
            {
                marks.edits.set(target.clone(), name.clone());
            }
        }
        Ok(())
    }
}

/// Stop even during the final cross-volume copy, before atomic replacement.
struct CancellableFile<'a>(File, &'a dyn Fn() -> bool);
impl Read for CancellableFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if (self.1)() {
            return Err(std::io::Error::other("cancelled"));
        }
        self.0.read(buf)
    }
}

pub(crate) fn bundle(
    mut doc: Document,
    dest: &Path,
    download: bool,
    english: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<BundleReport, String> {
    if !dest
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        || doc
            .path
            .as_deref()
            .is_some_and(|p| crate::preferences::same_workspace_path(dest, p))
    {
        return Err(text(
            english,
            "请另选一个 .zip 文件。",
            "Choose a separate .zip file.",
        ));
    }
    let source = doc.load(english)?;
    if source.len() as u64 > MAX_DOC_BYTES {
        return Err(too_large(english));
    }
    let mut marks = scan(&source, None, english)?;
    let mut assets = Assets::new(download, english, cancelled)?;
    assets.rewrite(&doc, &mut marks)?;
    let md = marks.edits.apply(&source, english)?;
    if md.len() as u64 > MAX_DOC_BYTES {
        return Err(too_large(english));
    }

    // Staging + atomic replacement prevent a partial archive on cancellation.
    let io = |e| io_error(english, e);
    let mut archive = zip::ZipWriter::new(tempfile::tempfile().map_err(io)?);
    let deflate_opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let stored_opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let md_name = bundle_markdown_name(doc.path.as_deref());
    archive
        .start_file(&md_name, deflate_opts)
        .map_err(|e| io_error(english, e))?;
    archive.write_all(md.as_bytes()).map_err(io)?;
    for name in &assets.files {
        if cancelled() {
            return Err(cancelled_message(english));
        }
        let opts = if name.ends_with(".svg") {
            deflate_opts
        } else {
            stored_opts
        };
        archive
            .start_file(name, opts)
            .map_err(|e| io_error(english, e))?;
        std::io::copy(
            &mut File::open(assets.dir.path().join(name)).map_err(io)?,
            &mut archive,
        )
        .map_err(io)?;
    }
    let mut file = archive.finish().map_err(|e| io_error(english, e))?;
    let len = file.metadata().map_err(io)?.len();
    file.rewind().map_err(io)?;
    if cancelled() {
        return Err(cancelled_message(english));
    }
    storage::copy_atomic_checked(dest, CancellableFile(file, cancelled), len, cancelled).map_err(
        |e| {
            if cancelled() {
                cancelled_message(english)
            } else {
                io_error(english, e)
            }
        },
    )?;
    Ok(BundleReport {
        images: assets.files.len(),
        warnings: assets.warnings,
    })
}

pub(super) fn too_large(english: bool) -> String {
    text(
        english,
        "文稿超过 32 MiB，请分批导出。",
        "The manuscript exceeds 32 MiB. Export fewer chapters at once.",
    )
}

fn chapter_title(doc: &Document, index: usize, english: bool) -> String {
    let fallback = doc
        .path
        .as_ref()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or(&doc.title)
        .trim();
    if fallback.is_empty() {
        if english {
            format!("Chapter {index}")
        } else {
            format!("第 {index} 篇")
        }
    } else {
        // Escape Markdown punctuation from filenames, including HTML and links.
        let mut out = String::new();
        for ch in fallback.chars() {
            if ch.is_ascii_punctuation() {
                out.push('\\');
            }
            out.push(if ch.is_control() { ' ' } else { ch });
        }
        out
    }
}

struct Chapter {
    doc: Document,
    body: String,
    marks: Scan,
    slugs: HashMap<String, String>,
}

fn cross_link<'a>(
    url: &str,
    current: &'a Chapter,
    chapters: &'a [Chapter],
    paths: &HashMap<PathBuf, usize>,
) -> Option<&'a str> {
    let (raw, frag) = url.split_once('#').unwrap_or((url, ""));
    let target = if raw.is_empty() {
        if frag.is_empty() {
            return None;
        }
        current
    } else {
        let path = decode_image_path(raw);
        if path.starts_with(['/', '\\']) || path.contains(':') {
            return None;
        }
        let mut key = current.doc.base.clone()?;
        for comp in Path::new(&path).components() {
            match comp {
                Component::CurDir => {}
                Component::Normal(s) => key.push(s),
                Component::ParentDir if key.pop() => {}
                _ => return None,
            }
        }
        let key = workspace_path_key(&key);
        let chapter = paths.get(&key).or_else(|| {
            if key.extension().is_none() {
                paths.get(&key.with_extension("md"))
            } else {
                None
            }
        })?;
        &chapters[*chapter]
    };
    target.slugs.get(&fragment_slug(frag)).map(String::as_str)
}

/// Keeps relative assets unique, even for identically named files in distinct
/// folders. The TempDir is held until preview/export has copied its images.
pub(crate) fn merge(
    docs: Vec<Document>,
    download: bool,
    english: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<MergedDocument, String> {
    if !(2..=MAX_CHAPTERS).contains(&docs.len()) {
        return Err(text(
            english,
            "请选择 2 至 256 篇 Markdown 文稿。",
            "Choose 2 to 256 Markdown documents.",
        ));
    }
    let mut assets = Assets::new(download, english, cancelled)?;
    let mut chapters = Vec::new();
    let mut paths = HashMap::new();
    let mut inputs = Vec::new();
    let mut global = HashMap::new();
    let mut heading_count = 0;
    let mut marks_count = 0;
    let mut url_bytes = 0;
    let mut bytes = 0;
    for (i, mut doc) in docs.into_iter().enumerate() {
        if cancelled() {
            return Err(cancelled_message(english));
        }
        let source = doc.load(english)?;
        bytes += source.len() as u64;
        if bytes > MAX_DOC_BYTES {
            return Err(too_large(english));
        }
        if let Some(path) = &doc.path {
            inputs.push(path.clone());
            paths.insert(workspace_path_key(path), i);
        }
        let body = strip_frontmatter(&source);
        let mut marks = scan(body, Some(i + 1), english)?;
        let mut chapter = body.to_owned();
        if marks.headings.first().is_none_or(|h| h.level != 1) {
            chapter = format!("# {}\n\n{body}", chapter_title(&doc, i + 1, english));
            marks = scan(&chapter, Some(i + 1), english)?;
        }
        marks_count += marks.headings.len() + marks.references.len();
        for r in &marks.references {
            count_urls(&mut url_bytes, r.url.len(), english)?;
        }
        if marks_count > MAX_MARKS {
            return Err(super::scan::too_many(english));
        }
        let mut slugs = HashMap::new();
        for h in &marks.headings {
            heading_count += 1;
            let slug = heading_slug(&h.plain, heading_count, &mut global);
            if slugs.is_empty() {
                slugs.insert(String::new(), slug.clone());
            }
            slugs.insert(h.slug.clone(), slug);
        }
        assets.rewrite(&doc, &mut marks)?;
        chapters.push(Chapter {
            doc,
            body: chapter,
            marks,
            slugs,
        });
    }
    let count = chapters.len();
    let mut out = String::new();
    for i in 0..chapters.len() {
        if cancelled() {
            return Err(cancelled_message(english));
        }
        let mut edits = std::mem::take(&mut chapters[i].marks.edits);
        let ch = &chapters[i];
        for r in &ch.marks.references {
            if !r.image
                && let Some(span) = &r.target
                && let Some(slug) = cross_link(&r.url, ch, &chapters, &paths)
            {
                edits.set(span.clone(), format!("#{slug}"));
            }
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&edits.apply(&ch.body, english)?);
        if out.len() as u64 > MAX_DOC_BYTES {
            return Err(too_large(english));
        }
    }
    // A fenced block or HTML comment left open at EOF in one input must
    // never consume the following chapter when documents are concatenated.
    let actual = pulldown_cmark::Parser::new_ext(&out, markdown_options())
        .filter(|event| {
            matches!(
                event,
                pulldown_cmark::Event::Start(pulldown_cmark::Tag::Heading { .. })
            )
        })
        .count();
    if actual != heading_count {
        return Err(text(
            english,
            "合并后标题结构发生变化，请检查篇末是否有未闭合的代码围栏或 HTML 标签。",
            "Merging changed the heading structure. Check chapter endings for an unclosed code fence or HTML tag.",
        ));
    }
    Ok(MergedDocument {
        source: out.into(),
        directory: assets.dir,
        inputs,
        chapters: count,
        warnings: assets.warnings,
    })
}
