//! Discover and install local Typst templates. Never compile code while scanning
//! or importing. A package contains a manifest and one self-contained entry.

use super::{RawManifest, TemplateConfig, TemplateDefaults, builtin_templates};
use crate::storage::MAX_DOC_BYTES;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

const MANIFEST: &str = "template.json";
const ENTRY: &str = "template.typ";

// The desktop keeps all source strings in memory and may refresh the catalog
// while a preview is open. Count invalid files and manifests as well as entries.
const MAX_CANDIDATES: usize = 256;
const MAX_SCAN_BYTES: u64 = 2 * MAX_DOC_BYTES;
const MAX_ISSUES: usize = 32;
const MAX_ISSUE_CHARS: usize = 384;

enum IdStatus {
    // A valid manifest may have a temporarily broken entry. Another valid
    // file with that ID can still load, but new installations must avoid it.
    Reserved,
    Active,
}

struct ScanBudget {
    slots: usize,
    bytes: u64,
    truncated: bool,
    ids: HashMap<String, IdStatus>,
}

impl Default for ScanBudget {
    fn default() -> Self {
        Self {
            slots: MAX_CANDIDATES,
            bytes: MAX_SCAN_BYTES,
            truncated: false,
            ids: HashMap::new(),
        }
    }
}

impl ScanBudget {
    fn check_install(&self, lang: TemplateIo, size: usize) -> Result<(), String> {
        // A partial list is unsafe for checking IDs. Never install a template
        // that could displace a file the next scan would otherwise find.
        if self.truncated || self.slots == 0 || size as u64 > self.bytes {
            return Err(lang.limit_message());
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct TemplateIo {
    english: bool,
}

impl TemplateIo {
    fn text(self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    fn io(self, path: &Path, error: io::Error) -> String {
        let path = crate::storage::display_path(path);
        match error.kind() {
            io::ErrorKind::AlreadyExists => format!(
                "{} {path}",
                self.text(
                    "目标已存在，未覆盖",
                    "Already exists, nothing was overwritten"
                )
            ),
            io::ErrorKind::NotFound => format!(
                "{} {path}",
                self.text("找不到文件或目录", "File or folder not found")
            ),
            _ => format!(
                "{} {path} ({error})",
                self.text("无法访问", "Cannot access")
            ),
        }
    }

    fn limit_message(self) -> String {
        let mib = MAX_SCAN_BYTES / 1024 / 1024;
        if self.english {
            format!(
                "The library can scan up to {MAX_CANDIDATES} local files or folders and {mib} MiB in total. Move unused templates out of this folder and refresh."
            )
        } else {
            format!(
                "模板库最多扫描 {MAX_CANDIDATES} 个本地文件或文件夹，合计 {mib} MiB。请移出不常用的模板后刷新。"
            )
        }
    }

    fn plain(self, path: &Path) -> Result<fs::Metadata, String> {
        let meta = fs::symlink_metadata(path).map_err(|e| self.io(path, e))?;
        // Windows junctions are reparse points even when not reported as symlinks.
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let link = meta.is_symlink();
        if link {
            return Err(self
                .text(
                    "模板文件和目录不能是链接",
                    "Template files and folders cannot be links",
                )
                .into());
        }
        Ok(meta)
    }

    fn absolute(self, path: &Path) -> Result<PathBuf, String> {
        std::path::absolute(path).map_err(|e| self.io(path, e))
    }

    fn check_size(self, bytes: u64) -> Result<(), String> {
        if bytes > MAX_DOC_BYTES {
            let limit = MAX_DOC_BYTES / 1024 / 1024;
            return Err(if self.english {
                format!("Template files must not exceed {limit} MiB")
            } else {
                format!("模板文件不能超过 {limit} MiB")
            });
        }
        Ok(())
    }

    fn read(self, path: &Path, budget: &mut ScanBudget) -> Result<String, String> {
        let metadata = self.plain(path)?;
        if !metadata.is_file() {
            return Err(self.text("需要常规文件", "Expected a regular file").into());
        }
        self.check_size(metadata.len())?;
        if metadata.len() > budget.bytes {
            budget.truncated = true;
            return Err(self.limit_message());
        }
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        let result = File::open(path).and_then(|file| {
            file.take(budget.bytes.min(MAX_DOC_BYTES) + 1)
                .read_to_end(&mut bytes)
        });
        let Some(remaining) = budget.bytes.checked_sub(bytes.len() as u64) else {
            budget.truncated = true;
            return Err(self.limit_message());
        };
        budget.bytes = remaining;
        result.map_err(|e| self.io(path, e))?;
        self.check_size(bytes.len() as u64)?;
        let mut contents = String::from_utf8(bytes)
            .map_err(|_| self.text("请将文件另存为 UTF-8 编码", "Save the file as UTF-8"))?;
        if contents.starts_with('\u{feff}') {
            contents.remove(0);
        }
        Ok(contents)
    }

    fn validate(self, source: &str) -> Result<(), String> {
        let mut slots = super::body_slots(source);
        if slots.next().is_none() {
            return Err(self
                .text(
                    "模板缺少正文占位符 {{BODY}}",
                    "Missing the {{BODY}} placeholder",
                )
                .into());
        }
        if slots.next().is_some() {
            return Err(self
                .text(
                    "模板只能包含一个正文占位符 {{BODY}}",
                    "Only one {{BODY}} placeholder is allowed",
                )
                .into());
        }
        Ok(())
    }

    // Validate each component before looking inside it, including nested
    // directories. Never join an absolute path or a parent traversal.
    fn entry(self, root: &Path, name: &str) -> Result<PathBuf, String> {
        let mut path = root.to_owned();
        for part in Path::new(name).components() {
            match part {
                Component::CurDir => continue,
                Component::Normal(segment)
                    if segment
                        .to_str()
                        .is_some_and(|s| !s.contains(':') && !s.ends_with(['.', ' '])) =>
                {
                    path.push(segment)
                }
                _ => {
                    return Err(self
                        .text(
                            "入口必须是包内的相对路径",
                            "Use a relative entry path within the package",
                        )
                        .into());
                }
            }
            self.plain(&path)?;
        }
        Ok(path)
    }

    // Also return the original manifest so importing doesn't lose third-party
    // metadata. The compiler uses only fields understood by RawManifest.
    fn load(
        self,
        source: &Path,
        budget: &mut ScanBudget,
    ) -> Result<(TemplateConfig, Option<String>), String> {
        let path = self.absolute(source)?;
        let (manifest, original) = if is_typ(&path) {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.contains(':'))
                .ok_or_else(|| self.text("请重命名模板文件", "Rename the template file"))?;
            (
                RawManifest {
                    id: format!("file:{name}"),
                    name: name.to_owned(),
                    description: "单文件 Typst 模板".into(),
                    description_en: "Single-file Typst template".into(),
                    defaults: TemplateDefaults {
                        show_cover: true,
                        show_toc: true,
                        toc_depth: 2,
                        shift_headings: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                None,
            )
        } else if path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(MANIFEST))
        {
            let root = path.parent().expect("a manifest file has a parent");
            self.plain(root)?;
            let raw = self.read(&path, budget)?;
            let invalid = self.text("无法解析 template.json", "Invalid template.json");
            if !raw.trim_start().starts_with('{') {
                return Err(invalid.into());
            }
            // Parse directly for useful line/column numbers and duplicate-key errors.
            let manifest: RawManifest =
                serde_json::from_str(&raw).map_err(|e| format!("{invalid} ({e})"))?;
            if manifest.id.trim().is_empty() {
                return Err(self
                    .text("template.json 缺少 id", "Missing id in template.json")
                    .into());
            }
            (manifest, Some(raw))
        } else {
            return Err(self
                .text(
                    "请选择 .typ 文件或 template.json",
                    "Choose a .typ file or template.json",
                )
                .into());
        };
        // Discard duplicate IDs before opening a potentially large entry.
        // Otherwise a shadowed package could hide later, unrelated files by
        // consuming the remaining scan budget.
        if matches!(budget.ids.get(&manifest.id), Some(IdStatus::Active)) {
            return Err(format!(
                "{} {}",
                self.text("重复的模板 ID", "Duplicate template ID"),
                manifest.id
            ));
        }
        budget.ids.insert(manifest.id.clone(), IdStatus::Reserved);
        let entry = if original.is_some() {
            let root = path.parent().expect("a manifest file has a parent");
            let name = match manifest.entry.trim() {
                "" => ENTRY,
                other => other,
            };
            let entry = self.entry(root, name)?;
            if entry.parent() == Some(root)
                && entry
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case(MANIFEST))
            {
                return Err(self
                    .text("入口不能是清单本身", "The manifest cannot be its own entry")
                    .into());
            }
            entry
        } else {
            path
        };
        let body = self.read(&entry, budget)?;
        self.validate(&body)?;
        budget.ids.insert(manifest.id.clone(), IdStatus::Active);
        Ok((manifest.custom(entry, body), original))
    }

    fn scan_one(
        self,
        path: &Path,
        budget: &mut ScanBudget,
    ) -> Result<Option<TemplateConfig>, String> {
        let meta = self.plain(path)?;
        if meta.is_dir() {
            let manifest = path.join(MANIFEST);
            if missing(&manifest) {
                if fs::symlink_metadata(path.join(ENTRY)).is_ok() {
                    return Err(self.text(
                        "缺少 template.json，单文件模板请直接放入模板目录",
                        "Missing template.json. Put a standalone .typ directly in the templates folder.",
                    ).to_owned());
                }
                return Ok(None);
            }
            self.load(&manifest, budget).map(|(tpl, _)| Some(tpl))
        } else if is_typ(path) {
            self.load(path, budget).map(|(tpl, _)| Some(tpl))
        } else {
            Ok(None)
        }
    }

    fn ensure_dir(self, root: &Path) -> Result<PathBuf, String> {
        let path = self.absolute(root)?;
        if missing(&path) {
            fs::create_dir_all(&path).map_err(|e| self.io(&path, e))?;
        }
        if !self.plain(&path)?.is_dir() {
            return Err(self
                .text("模板目录不可用", "Template folder unavailable")
                .into());
        }
        Ok(path)
    }

    fn save(self, path: &Path, data: &str) -> Result<(), String> {
        self.check_size(data.len() as u64)?;
        let mut file = File::create_new(path).map_err(|e| self.io(path, e))?;
        if let Err(e) = file
            .write_all(data.as_bytes())
            .and_then(|_| file.sync_all())
        {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(self.io(path, e));
        }
        Ok(())
    }

    // Only write inside a directory we exclusively created. Publish the
    // manifest last. On failure remove only files created by this operation.
    fn save_package(
        self,
        dir: &Path,
        body: &str,
        json: &str,
        budget: &ScanBudget,
    ) -> Result<PathBuf, String> {
        let path = dir.join(ENTRY);
        let result = budget
            .check_install(self, body.len().saturating_add(json.len()))
            .and_then(|_| self.save(&path, body))
            .and_then(|_| {
                self.save(&dir.join(MANIFEST), json).inspect_err(|_| {
                    let _ = fs::remove_file(&path);
                })
            });
        if result.is_err() {
            let _ = fs::remove_dir(dir);
        }
        result.map(|_| path)
    }
}

impl RawManifest {
    fn custom(mut self, path: PathBuf, source: String) -> TemplateConfig {
        if self.defaults.toc_depth == 0 {
            self.defaults.toc_depth = 2;
        }
        TemplateConfig {
            name: if self.name.trim().is_empty() {
                self.id.clone()
            } else {
                self.name
            },
            id: self.id,
            name_en: self.name_en,
            description: self.description,
            description_en: self.description_en,
            version: self.version,
            author: self.author,
            tags: self.tags,
            tags_en: self.tags_en,
            builtin: false,
            base_template: self.base_template,
            source_path: Some(path),
            entry_source: source,
            defaults: self.defaults,
            labels: self.labels,
            labels_en: self.labels_en,
        }
    }
}

fn is_typ(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("typ"))
}

/// Inspect just the existing destination, independently of scan limits,
/// duplicate IDs and which template the caller selected.
pub(in crate::export::typst) fn is_template_file(root: &Path, relative: &Path) -> bool {
    let Some(first) = relative.iter().next() else {
        return true;
    };
    let candidate = root.join(first);
    let io = TemplateIo { english: true };
    let mut budget = ScanBudget::default();
    if relative == Path::new(first) {
        // Plain exported .typ files can coexist with single-file templates.
        if !is_typ(&candidate) {
            return first.eq_ignore_ascii_case(MANIFEST);
        }
        return match io.read(&candidate, &mut budget) {
            Ok(text) => super::body_slots(&text).next().is_some(),
            Err(_) => true,
        };
    }
    let manifest = candidate.join(MANIFEST);
    if missing(&manifest) {
        return false;
    }
    let output = root.join(relative);
    if crate::preferences::same_workspace_path(&output, &manifest) {
        return true;
    }
    // A broken or unreadable manifest cannot safely identify its entry.
    let Ok(text) = io.read(&manifest, &mut budget) else {
        return true;
    };
    let Ok(raw) = serde_json::from_str::<RawManifest>(&text) else {
        return true;
    };
    let entry = match raw.entry.trim() {
        "" => ENTRY,
        name => name,
    };
    if crate::preferences::same_workspace_path(&output, &candidate.join(entry)) {
        return true;
    }
    // The manifest itself may name its entry using a Windows short path.
    #[cfg(windows)]
    if let Ok(path) = io.entry(&candidate, entry)
        && let Ok(real) = fs::canonicalize(path)
    {
        return crate::preferences::same_workspace_path(&output, &real);
    }
    false
}

fn missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

fn report(issues: &mut Vec<String>, mut message: String) {
    // Keep at most one extra diagnostic as the truncation signal.
    if issues.len() > MAX_ISSUES {
        return;
    }
    if let Some((end, last)) = message.char_indices().nth(MAX_ISSUE_CHARS - 1)
        && end + last.len_utf8() < message.len()
    {
        message.truncate(end);
        message.push('…');
        message.shrink_to_fit();
    }
    issues.push(message);
}

/// Built-ins take priority, then standalone files and finally packages. A
/// package cannot shadow a standalone template by claiming its file: ID.
pub fn scan_templates(
    custom_dir: Option<&Path>,
    english: bool,
) -> (Vec<TemplateConfig>, Vec<String>) {
    scan_library(
        custom_dir,
        TemplateIo { english },
        &mut ScanBudget::default(),
    )
}

fn scan_library(
    custom_dir: Option<&Path>,
    lang: TemplateIo,
    budget: &mut ScanBudget,
) -> (Vec<TemplateConfig>, Vec<String>) {
    let mut templates = builtin_templates();
    budget
        .ids
        .extend(templates.iter().map(|t| (t.id.clone(), IdStatus::Active)));
    let mut problems = Vec::new();
    let Some(dir) = custom_dir else {
        return (templates, problems);
    };
    if missing(dir) {
        return (templates, problems);
    }
    let entries = match lang
        .plain(dir)
        .and_then(|_| fs::read_dir(dir).map_err(|e| lang.io(dir, e)))
    {
        Ok(entries) => entries,
        Err(e) => {
            budget.truncated = true;
            report(&mut problems, e);
            return (templates, problems);
        }
    };
    // read_dir ordering is unspecified. Retain only the first N candidates
    // by sorted path, even when a directory contains many thousands of files.
    let mut paths = BTreeSet::new();
    let mut overflow = false;
    let mut unreadable = None;
    for entry in entries {
        match entry {
            Ok(item) => {
                let path = item.path();
                let file = item.file_type().is_ok_and(|kind| kind.is_file());
                if file && !is_typ(&path) {
                    continue;
                }
                paths.insert((!file, path));
                if paths.len() > budget.slots {
                    paths.pop_last();
                    overflow = true;
                }
            }
            Err(e) => {
                unreadable.get_or_insert(e);
            }
        }
    }
    budget.slots -= paths.len();
    let mut names: HashSet<_> = templates
        .iter()
        .map(|t| t.display_name(lang.english).to_lowercase())
        .collect();
    for (_, path) in paths {
        let issue = |reason: &str| {
            format!(
                "{} — {reason}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        };
        match lang.scan_one(&path, budget) {
            Ok(Some(tpl)) => {
                let name = tpl.display_name(lang.english);
                if !names.insert(name.to_lowercase()) {
                    report(
                        &mut problems,
                        issue(&format!(
                            "{} {name}",
                            lang.text("模板名称重复", "Duplicate display name")
                        )),
                    );
                }
                templates.push(tpl);
            }
            Ok(None) => {}
            Err(_) if budget.truncated => break,
            Err(e) => report(&mut problems, issue(&e)),
        }
    }
    budget.truncated |= overflow;
    if budget.truncated {
        problems.insert(0, lang.limit_message());
    }
    if let Some(error) = unreadable {
        budget.truncated = true;
        problems.insert(0, lang.io(dir, error));
    }
    if problems.len() > MAX_ISSUES {
        problems.truncate(MAX_ISSUES - 1);
        problems.push(
            lang.text(
                "已省略更多提示。处理上述问题后请刷新模板库。",
                "More issues were omitted. Fix the listed issues and refresh the library.",
            )
            .to_owned(),
        );
    }
    (templates, problems)
}

fn scan_for_install(
    root: &Path,
    lang: TemplateIo,
) -> Result<(Vec<TemplateConfig>, ScanBudget), String> {
    let mut budget = ScanBudget::default();
    let (existing, issues) = scan_library(Some(root), lang, &mut budget);
    if budget.truncated {
        return Err(issues
            .into_iter()
            .next()
            .unwrap_or_else(|| lang.limit_message()));
    }
    budget.check_install(lang, 1)?;
    Ok((existing, budget))
}

// User-facing labels and third-party IDs are never used as paths directly.
// A fixed prefix also keeps DOS device names such as AUX safe on Windows.
fn slug(label: &str) -> String {
    let mut slug = String::new();
    for c in label.chars().take(40) {
        if c.is_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    if slug.is_empty() {
        "template".into()
    } else {
        slug.trim_end_matches('-').to_owned()
    }
}

fn reserve_directory(
    root: &Path,
    stem: &str,
    budget: &ScanBudget,
    lang: TemplateIo,
) -> Result<(String, PathBuf), String> {
    let mut index = 1;
    loop {
        let id = if index == 1 {
            stem.to_owned()
        } else {
            format!("{stem}-{index}")
        };
        index += 1;
        if budget.ids.contains_key(&id) {
            continue;
        }
        let dir = root.join(&id);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok((id, dir)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(lang.io(&dir, e)),
        }
    }
}

/// Create an independently editable template from a built-in, including any
/// palette edits already applied to its source by the caller.
pub fn create_template_copy(
    custom_dir: &Path,
    template: &TemplateConfig,
    name: &str,
    english: bool,
) -> Result<TemplateConfig, String> {
    let lang = TemplateIo { english };
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(lang
            .text("请输入单行模板名称", "Enter a template name on one line")
            .into());
    }
    if !template.builtin {
        return Err(lang
            .text("请选择一个内置模板", "Choose a built-in template")
            .into());
    }
    lang.validate(&template.entry_source)?;
    let root = lang.ensure_dir(custom_dir)?;
    let (existing, budget) = scan_for_install(&root, lang)?;
    let used_names: HashSet<_> = existing
        .iter()
        .flat_map(|t| [&t.name, &t.name_en])
        .map(|s| s.to_lowercase())
        .collect();
    let mut label = name.to_owned();
    let mut suffix = 2;
    while used_names.contains(&label.to_lowercase()) {
        label = format!("{name} ({suffix})");
        suffix += 1;
    }
    let (id, dir) = reserve_directory(&root, &format!("custom-{}", slug(name)), &budget, lang)?;
    let manifest = RawManifest {
        id,
        base_template: template.id.clone(),
        name: label,
        description: format!("基于「{}」的自定义模板。", template.display_name(false)),
        description_en: format!("Custom template based on {}.", template.display_name(true)),
        version: "1.0.0".into(),
        tags: template.tags.clone(),
        tags_en: template.tags_en.clone(),
        entry: ENTRY.into(),
        defaults: template.defaults.clone(),
        labels: template.labels.clone(),
        labels_en: template.labels_en.clone(),
        ..Default::default()
    };
    let tips = lang.text(
        "// 查找 #let C- 调整配色，查找 #set text 调整字体和字号。保留文末的 BODY 占位符。\n// 在 template.json 中修改模板名称和默认设置。保存后刷新模板库即可查看效果。\n",
        "// Look for #let C- to change colors and #set text to change fonts. Keep the BODY placeholder.\n// Edit the name and defaults in template.json. Save both files and refresh the template library.\n",
    );
    let body = format!("{tips}\n{}", template.entry_source);
    let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    let path = lang.save_package(&dir, &body, &json, &budget)?;
    Ok(manifest.custom(path, body))
}

/// Install a standalone .typ or a package selected by its template.json.
/// Only the manifest and the entry are used. No external assets or imports
/// are copied, and selecting a source never grants it execution.
pub fn import_template(
    custom_dir: &Path,
    source: &Path,
    english: bool,
) -> Result<TemplateConfig, String> {
    let lang = TemplateIo { english };
    let (mut template, manifest) = lang.load(source, &mut ScanBudget::default())?;
    let (_, budget) = scan_for_install(custom_dir, lang)?;
    if budget.ids.contains_key(&template.id) {
        return Err(format!(
            "{} {}",
            lang.text(
                "模板 ID 已存在，未覆盖",
                "Template ID already exists, nothing was overwritten"
            ),
            template.id
        ));
    }
    let root = lang.ensure_dir(custom_dir)?;
    let entry = template
        .source_path
        .as_deref()
        .expect("validated entry path");
    let path = if let Some(mut json) = manifest {
        // Keep hand-formatted JSON verbatim when the entry is already in
        // the standard location. Flatten other entries into a portable pair.
        if entry != lang.absolute(source)?.with_file_name(ENTRY) {
            let mut raw: serde_json::Map<String, Value> =
                serde_json::from_str(&json).map_err(|e| e.to_string())?;
            raw.insert("entry".into(), Value::String(ENTRY.into()));
            json = serde_json::to_string_pretty(&raw).map_err(|e| e.to_string())?;
        }
        let (_, dir) = reserve_directory(
            &root,
            &format!("import-{}", slug(&template.id)),
            &budget,
            lang,
        )?;
        lang.save_package(&dir, &template.entry_source, &json, &budget)?
    } else {
        budget.check_install(lang, template.entry_source.len())?;
        let path = root.join(entry.file_name().expect("validated file name"));
        lang.save(&path, &template.entry_source)?;
        path
    };
    template.source_path = Some(path);
    Ok(template)
}

#[cfg(test)]
mod tests;
