//! End-to-end Markdown -> Typst -> PDF export pipeline.

pub mod compiler;
pub mod frontmatter;
#[cfg(any(feature = "desktop", test))]
pub(crate) mod preview;
pub mod runner;
pub mod templates;

use crate::export::MermaidHook;
use frontmatter::{DocumentMetadata, infer_first_heading, parse_frontmatter};
use runner::{TypstAvailability, compile_typst_to_pdf, detect_typst};
use std::fs;
use std::path::{Path, PathBuf};
use templates::{TemplateConfig, apply_template_localized, list_templates};

#[derive(Clone)]
pub struct TypstExportRequest<'a> {
    pub markdown: &'a str,
    pub source_dir: Option<&'a Path>,
    pub output_pdf_path: &'a Path,
    pub output_typ_only: bool,
    pub template_id: &'a str,
    pub custom_templates_dir: Option<&'a Path>,
    pub metadata: DocumentMetadata,
    pub render_mermaid: Option<MermaidHook<'a>>,
}

#[derive(Clone, Debug)]
pub struct TypstExportResult {
    pub output_path: PathBuf,
    pub typ_source: String,
    /// The first warning_count entries in logs are conversion and compiler warnings.
    pub warning_count: usize,
    pub logs: Vec<String>,
}

pub fn default_metadata_for_doc(markdown: &str, fallback_title: &str) -> DocumentMetadata {
    let fm = parse_frontmatter(markdown);
    let title = fm
        .title
        .or_else(|| infer_first_heading(markdown))
        .unwrap_or_else(|| fallback_title.to_owned());
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    DocumentMetadata {
        title,
        subtitle: fm.subtitle.unwrap_or_default(),
        author: fm.author.unwrap_or_default(),
        date: fm.date.unwrap_or(today),
        version: fm.version.unwrap_or_default(),
        organization: fm.organization.unwrap_or_default(),
        status: fm.status.unwrap_or_default(),
        show_cover: fm.show_cover.unwrap_or(true),
        show_toc: fm.show_toc.unwrap_or(true),
        toc_depth: fm.toc_depth.unwrap_or(2),
        shift_headings: fm.shift_headings.unwrap_or(true),
        lang: fm.lang.unwrap_or_default(),
        paper: fm.paper.unwrap_or_default(),
        margin: fm.margin,
        chapter_break: fm.chapter_break,
        print_friendly: fm.print_friendly,
        title_mode: fm.title_mode,
        compact: fm.compact,
        layout: fm.layout,
    }
}

pub fn find_template<'a>(list: &'a [TemplateConfig], id: &str) -> Option<&'a TemplateConfig> {
    list.iter().find(|t| t.id == id).or_else(|| list.first())
}

/// A save dialog can return a new file below a junction, or a directory
/// tree that does not yet exist. Resolve the deepest existing ancestor first.
fn export_path_key(path: &Path, resolve_links: bool) -> PathBuf {
    use std::path::Component;

    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut key = PathBuf::new();
    let mut tail = absolute.as_path();
    if resolve_links {
        for ancestor in absolute.ancestors() {
            if let Ok(real) = fs::canonicalize(ancestor) {
                key = real;
                tail = absolute.strip_prefix(ancestor).unwrap();
                break;
            }
        }
    }
    for part in tail.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                key.pop();
            }
            #[cfg(windows)]
            Component::Normal(name) => {
                key.push(name.to_string_lossy().trim_end_matches(['.', ' ']))
            }
            _ => key.push(part),
        }
    }
    #[cfg(windows)]
    let key = crate::preferences::workspace_path_key(&key);
    key
}

/// The desktop reserves its entire managed library, even before first use.
#[cfg(any(feature = "desktop", test))]
pub(crate) fn export_targets_template_dir(destination: &Path, library: &Path) -> bool {
    [false, true].into_iter().any(|resolve_links| {
        export_path_key(destination, resolve_links)
            .starts_with(export_path_key(library, resolve_links))
    })
}

/// Library callers may keep exports next to templates. Check only the
/// affected file or package, including when a built-in template was selected.
fn export_overwrites_template(destination: &Path, library: &Path) -> bool {
    if matches!(destination.try_exists(), Ok(false)) {
        return false;
    }
    let output = export_path_key(destination, true);
    let root = export_path_key(library, true);
    output
        .strip_prefix(&root)
        .is_ok_and(|relative| templates::is_template_file(&root, relative))
}

pub(super) fn number_figures(template: &TemplateConfig, meta: &DocumentMetadata) -> bool {
    template.layout_family().is_some_and(|family| {
        meta.layout
            .number_figures
            .unwrap_or(matches!(family, "formal-spec" | "research-paper"))
            && template.supports_numbered_tables()
    })
}

struct TempDirGuard(Option<PathBuf>);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn temporary_build_dir() -> Result<(PathBuf, TempDirGuard), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TYPST_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TYPST_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "marktype-typst-{}-{}-{seq}",
        std::process::id(),
        chrono::Local::now().timestamp_millis()
    ));
    fs::create_dir(&dir).map_err(|e| format!("Failed to create temp build dir: {e}"))?;
    let guard = TempDirGuard(Some(dir.clone()));
    Ok((dir, guard))
}

/// Check the compiler's output before opening a staging file next to the
/// destination. Read the signature and trailer from the same handle we copy.
fn publish_pdf(compiled: &Path, destination: &Path) -> Result<(), crate::storage::StorageError> {
    use crate::storage::{StorageError, copy_atomic_file};
    use std::io::{Read, Seek, SeekFrom};

    if !fs::symlink_metadata(compiled)?.is_file() {
        return Err(StorageError::Io("Missing regular PDF output".into()));
    }
    let mut file = fs::File::open(compiled)?;
    let len = file.metadata()?.len();
    let mut header = [0; 5];
    file.read_exact(&mut header)?;
    let mut trailer = [0; 128];
    let start = len.saturating_sub(trailer.len() as u64);
    file.seek(SeekFrom::Start(start))?;
    let tail = &mut trailer[..(len - start) as usize];
    file.read_exact(tail)?;
    if &header != b"%PDF-"
        || !tail.trim_ascii_end().ends_with(b"%%EOF")
        || !tail.windows(9).any(|part| part == b"startxref")
    {
        return Err(StorageError::Io("Invalid or truncated PDF output".into()));
    }
    file.rewind()?;
    copy_atomic_file(destination, file, len)
}

pub fn run_typst_export(req: TypstExportRequest<'_>) -> Result<TypstExportResult, String> {
    run_typst_export_localized(req, false)
}

/// Use the selected publishing language for the template's fixed labels.
pub fn run_typst_export_localized(
    req: TypstExportRequest<'_>,
    english: bool,
) -> Result<TypstExportResult, String> {
    run_selected_export(req, english, None)
}

pub(crate) fn run_selected_export(
    req: TypstExportRequest<'_>,
    english: bool,
    expected_source: Option<&Path>,
) -> Result<TypstExportResult, String> {
    let all_templates = if templates::is_builtin(req.template_id) {
        list_templates(None)
    } else {
        list_templates(req.custom_templates_dir)
    };
    // The selected template may have changed after the dialog opened.
    // Do not silently substitute a different template when exporting.
    let template = all_templates
        .iter()
        .find(|t| t.id == req.template_id && t.entry_source.contains("{{BODY}}"))
        .ok_or_else(|| {
            if english {
                format!(
                    "Typst template '{}' is unavailable or missing {{{{BODY}}}}.",
                    req.template_id
                )
            } else {
                format!(
                    "Typst 模板「{}」不可用或缺少 {{{{BODY}}}}。",
                    req.template_id
                )
            }
        })?;

    // A second package with a duplicate id can surface when the original
    // disappears. Never apply its code to the document without reselection.
    if expected_source.is_some() && expected_source != template.source_path.as_deref() {
        return Err(if english {
            "The template file changed. Refresh the library and select the template again."
        } else {
            "模板文件位置已变更，请刷新模板库并重新选择。"
        }
        .into());
    }

    if req
        .custom_templates_dir
        .is_some_and(|dir| export_overwrites_template(req.output_pdf_path, dir))
    {
        use crate::i18n::{UiLanguage, tr};
        let lang = if english {
            UiLanguage::En
        } else {
            UiLanguage::ZhCn
        };
        return Err(tr(lang, "export.destination_template"));
    }

    if let Some(parent) = req.output_pdf_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create export parent directory: {e}"))?;
    }

    let (work_dir, _temp_guard) = if req.output_typ_only {
        let dir = req
            .output_pdf_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        (dir, TempDirGuard(None))
    } else {
        temporary_build_dir()?
    };

    // Custom templates may ignore the cover flag or omit the title entirely.
    // Only remove a duplicate automatically when we know it is displayed.
    let title = match req.metadata.title_mode.as_str() {
        "hide" => compiler::OpeningTitle::Hide,
        "keep" => compiler::OpeningTitle::Keep,
        _ if template.displays_title(&req.metadata) => {
            compiler::OpeningTitle::Auto(&req.metadata.title)
        }
        _ => compiler::OpeningTitle::Keep,
    };
    let compiled = compiler::compile_markdown_to_typst_localized(
        req.markdown,
        req.source_dir,
        &work_dir,
        req.render_mermaid,
        compiler::CompilerOptions {
            shift_headings: req.metadata.shift_headings,
            english,
            title,
            number_figures: number_figures(template, &req.metadata),
        },
    );
    let mut logs = compiled.warnings;

    // A single document H1 often has an introduction before its sections.
    // Promoting those sections must not strand the introduction on its own page.
    let mut metadata = req.metadata;
    if compiled.omitted_title
        && template.layout_family().is_some()
        && metadata.chapter_break.is_none()
    {
        metadata.chapter_break = Some(false);
    }
    let full_typ = apply_template_localized(template, &metadata, &compiled.body, english);

    if req.output_typ_only {
        let warning_count = logs.len();
        crate::storage::write_atomic_file(req.output_pdf_path, full_typ.as_bytes())
            .map_err(|e| format!("Failed to write .typ file: {e}"))?;
        logs.push(format!(
            "Wrote Typst source: {}",
            req.output_pdf_path.display()
        ));
        return Ok(TypstExportResult {
            output_path: req.output_pdf_path.to_path_buf(),
            typ_source: full_typ,
            warning_count,
            logs,
        });
    }

    let TypstAvailability::Found {
        path: typst_bin,
        version,
    } = detect_typst()
    else {
        return Err(
            "Typst CLI (typst.exe) not found. Install Typst or export .typ source directly.".into(),
        );
    };
    let main_typ = work_dir.join("main.typ");
    fs::write(&main_typ, full_typ.as_bytes())
        .map_err(|e| format!("Failed to write temporary main.typ: {e}"))?;

    let compiled_pdf = work_dir.join("main.pdf");
    let compiler_logs = compile_typst_to_pdf(&typst_bin, &main_typ, &compiled_pdf)?;
    publish_pdf(&compiled_pdf, req.output_pdf_path).map_err(|e| {
        if english {
            format!("Failed to save the PDF: {e}")
        } else {
            format!("保存 PDF 失败：{e}")
        }
    })?;
    // Typst prints the source location and hints on separate lines. Keep them
    // with their warning so the UI counts diagnostics rather than lines.
    let (warnings, notes): (Vec<_>, Vec<_>) = compiler_logs
        .chunk_by(|_, next| !next.starts_with("warning:"))
        .map(|block| block.join("\n"))
        .partition(|block| block.starts_with("warning:"));
    logs.extend(warnings);
    let warning_count = logs.len();
    logs.push(format!("Using {version} ({})", typst_bin.display()));
    logs.extend(notes);
    logs.push(format!("Exported PDF: {}", req.output_pdf_path.display()));

    Ok(TypstExportResult {
        output_path: req.output_pdf_path.to_path_buf(),
        typ_source: full_typ,
        warning_count,
        logs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_pdf_output_never_replaces_a_previous_export() {
        let tmp = tempfile::tempdir().unwrap();
        let output = tmp.path().join("report.pdf");
        let compiled = tmp.path().join("main.pdf");
        fs::write(&output, "previous").unwrap();
        for bad in [
            "",
            "%PDF-1.7\nstartxref\n12\n",
            "%PDF-1.7\n%%EOF",
            "not PDF",
        ] {
            fs::write(&compiled, bad).unwrap();
            assert!(publish_pdf(&compiled, &output).is_err());
            assert_eq!(fs::read(&output).unwrap(), b"previous");
        }
    }

    #[test]
    fn pdf_export_replaces_only_the_destination_after_successful_compilation() {
        if !matches!(detect_typst(), TypstAvailability::Found { .. }) {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("library");
        fs::create_dir(&library).unwrap();
        let template = library.join("memo.typ");
        let output = tmp.path().join("report.pdf");
        let previous = tmp.path().join("previous.pdf");
        fs::write(&previous, "previous").unwrap();
        fs::hard_link(&previous, &output).unwrap();
        let req = TypstExportRequest {
            markdown: "Hello",
            source_dir: None,
            output_pdf_path: &output,
            output_typ_only: false,
            template_id: "file:memo",
            custom_templates_dir: Some(&library),
            metadata: default_metadata_for_doc("", "Report"),
            render_mermaid: None,
        };
        fs::write(&template, "#panic(\"stop\")\n{{BODY}}").unwrap();
        assert!(run_typst_export(req.clone()).is_err());
        assert_eq!(fs::read(&output).unwrap(), b"previous");
        fs::write(&template, "{{BODY}}").unwrap();
        run_typst_export(req).unwrap();
        assert!(fs::read(&output).unwrap().starts_with(b"%PDF-"));
        assert_eq!(fs::read(&previous).unwrap(), b"previous");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 3);
    }

    #[test]
    fn desktop_protects_the_managed_library_for_all_export_formats() {
        let tmp = tempfile::tempdir().unwrap();
        let root = templates::user_templates_dir(tmp.path());
        for name in ["report.html", "report.pdf", "source.typ", "template.json"] {
            assert!(export_targets_template_dir(&root.join(name), &root));
            assert!(export_targets_template_dir(
                &tmp.path().join("other/../templates/pkg").join(name),
                &root
            ));
            assert!(!export_targets_template_dir(
                &tmp.path().join("templates-other").join(name),
                &root
            ));
        }
        assert!(!root.exists());
        fs::create_dir(&root).unwrap();
        assert!(export_targets_template_dir(
            &fs::canonicalize(&root).unwrap().join("new/subdir/out.pdf"),
            &root
        ));
        #[cfg(windows)]
        assert!(export_targets_template_dir(
            &tmp.path().join(r"TEMPLATES.\other\new.html"),
            &root
        ));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn template_protection_resolves_links_for_new_and_existing_outputs() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("templates");
        let alias = tmp.path().join("alias");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("memo.typ"), "{{BODY}}").unwrap();
        #[cfg(windows)]
        if let Err(err) = std::os::windows::fs::symlink_dir(&root, &alias) {
            if err.raw_os_error() == Some(1314) {
                return; // Windows may require privileges to create symlinks.
            }
            panic!("{err}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        assert!(export_targets_template_dir(
            &alias.join("new/a.html"),
            &root
        ));
        assert!(export_overwrites_template(&alias.join("memo.typ"), &root));
    }

    #[test]
    fn public_exports_keep_existing_templates_and_manifests_intact() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let package = root.join("pkg");
        fs::create_dir_all(package.join("src")).unwrap();
        let standalone = root.join("memo.typ");
        let manifest = package.join("template.json");
        let entry = package.join("src/main.typ");
        fs::write(&standalone, "{{BODY}}").unwrap();
        fs::write(&manifest, r#"{"id":"pkg","entry":"./src/main.typ"}"#).unwrap();
        fs::write(&entry, "Header\n{{BODY}}").unwrap();
        let export = |dest: &Path, source: bool| {
            run_typst_export_localized(
                TypstExportRequest {
                    markdown: "Keep me",
                    source_dir: None,
                    output_pdf_path: dest,
                    output_typ_only: source,
                    template_id: "tech-doc",
                    custom_templates_dir: Some(root),
                    metadata: default_metadata_for_doc("", "Test"),
                    render_mermaid: None,
                },
                source,
            )
        };
        for path in [&standalone, &manifest, &entry] {
            let before = fs::read(path).unwrap();
            assert!(export(path, true).unwrap_err().contains("template"));
            assert!(export(path, false).unwrap_err().contains("模板"));
            assert_eq!(fs::read(path).unwrap(), before);
        }
        #[cfg(windows)]
        assert!(export_overwrites_template(&root.join("MEMO.TYP"), root));
        let output = root.join("plain.typ");
        export(&output, true).unwrap();
        export(&output, true).unwrap();
        let pdf = package.join("report.pdf");
        fs::write(&pdf, "%PDF-").unwrap();
        assert!(!export_overwrites_template(&pdf, root));
    }

    #[test]
    fn changed_template_origin_requires_a_new_selection() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("templates");
        let first = library.join("first");
        let second = library.join("second");
        for dir in [&first, &second] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("template.json"), r#"{"id":"memo"}"#).unwrap();
            fs::write(dir.join("template.typ"), "{{BODY}}").unwrap();
        }
        let first_path = list_templates(Some(&library))
            .into_iter()
            .find(|t| t.id == "memo")
            .unwrap()
            .source_path
            .unwrap();
        fs::remove_file(first_path.parent().unwrap().join("template.json")).unwrap();
        let output = tmp.path().join("document.typ");
        let req = TypstExportRequest {
            markdown: "# Title",
            source_dir: None,
            output_pdf_path: &output,
            output_typ_only: true,
            template_id: "memo",
            custom_templates_dir: Some(&library),
            metadata: default_metadata_for_doc("# Title", ""),
            render_mermaid: None,
        };
        let error = run_selected_export(req, true, Some(&first_path)).unwrap_err();
        assert!(error.contains("Refresh"), "{error}");
        assert!(!output.exists());
    }

    #[test]
    fn numbered_objects_link_forward_and_respect_existing_heading_anchors() {
        let tmp = tempfile::tempdir().unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"/>"#;
        fs::write(tmp.path().join("figure.svg"), svg).unwrap();
        let mut md = String::from(
            r#"---
showCover: false
showToc: false
---
[First](#fig-1) [Second](#fig-2) [Diagram](#fig-3) [Table](#tbl-1) [Equation](#eq-1)
[Heading](#eq-2) [Missing](#fig-9)

An inline ![icon](figure.svg) and $x$.

![Caption](figure.svg)

![](figure.svg)

~~~mermaid
graph LR
~~~

$$x = 2$$

## eq-2

| No. | Value |
|---:|:---|
"#,
        );
        for row in 1..=60 {
            md.push_str(&format!("| {row} | ok |\n"));
        }
        let path = tmp.path().join("objects.typ");
        let export = |id: &str, numbering| {
            let mut metadata = default_metadata_for_doc(&md, "Objects");
            metadata.layout.number_figures = numbering;
            run_typst_export(TypstExportRequest {
                markdown: &md,
                source_dir: Some(tmp.path()),
                output_pdf_path: &path,
                output_typ_only: true,
                template_id: id,
                custom_templates_dir: None,
                metadata,
                render_mermaid: Some(&|_| Some(svg.to_owned())),
            })
            .unwrap()
            .typ_source
        };
        for (id, enabled) in [("formal-spec", Some(false)), ("tech-doc", None)] {
            let plain = export(id, enabled);
            assert!(!plain.contains("#mt-ref("));
            assert!(!plain.contains("#mt-numbered-table("));
            assert!(plain.contains("caption: [Caption]"));
        }
        let numbered = export("formal-spec", None);
        assert!(numbered.contains("table.header(mt-table-caption(1, 2), "));
        assert!(numbered.contains("#link(<mt-h-1>)[Heading]"));
        assert!(numbered.contains("#mt-ref(\"fig\", 1)[First]"));
        if let TypstAvailability::Found { path: bin, .. } = detect_typst() {
            // Check real destinations, including a link to a multipage table,
            // and make sure unresolved numbers produce no dead PDF link.
            let checks = r#"
#context {
  let figs = query(figure.where(kind: image))
  let eqs = query(math.equation.where(block: true))
  assert.eq(figs.len(), 3)
  assert.eq(eqs.len(), 1)
  assert.eq(eqs.first().numbering, "(1)")
  let links = query(link)
  assert.eq(links.len(), 6)
  assert.eq(links.at(0).dest, figs.first().location())
  assert.eq(links.at(2).dest, figs.last().location())
  assert.eq(links.at(3).dest, query(<mt-tbl-1>).first().location())
  assert.eq(links.at(4).dest, eqs.first().location())
  assert.eq(links.at(5).dest, <mt-h-1>)
}
"#;
            fs::write(&path, numbered + checks).unwrap();
            compile_typst_to_pdf(&bin, &path, &path.with_extension("pdf")).unwrap();
        }
    }

    #[test]
    fn document_title_uses_parsed_heading_and_ignores_nested_or_literal_hashes() {
        let md = concat!(
            "~~~text\n# Code sample\n~~~\n\n",
            "> # Quoted title\n\n- # Nested title\n\n",
            "**Project** [release](https://example.org) `v2` &amp; ==notes==\n===\n",
        );
        assert_eq!(
            infer_first_heading(md).as_deref(),
            Some("Project release v2 & notes")
        );
        assert_eq!(
            infer_first_heading("# **更新**记录 ###").as_deref(),
            Some("更新记录")
        );
        assert_eq!(infer_first_heading("    # not a title\n"), None);
    }

    #[test]
    fn only_matching_opening_titles_are_deduplicated_without_losing_links_or_tasks() {
        let tmp = tempfile::tempdir().unwrap();
        let has_typst = matches!(detect_typst(), TypstAvailability::Found { .. });
        let export = |markdown: &str, template_id: &str, compile: bool| {
            let as_pdf = compile && has_typst;
            run_typst_export(TypstExportRequest {
                markdown,
                source_dir: None,
                output_pdf_path: &tmp
                    .path()
                    .join(if as_pdf { "test.pdf" } else { "test.typ" }),
                output_typ_only: !as_pdf,
                template_id,
                custom_templates_dir: None,
                metadata: default_metadata_for_doc(markdown, "Fallback"),
                render_mermaid: None,
            })
            .unwrap()
            .typ_source
        };
        let rich = concat!(
            "---\nshowCover: false\n---\n\n# **Weekly** review\n\n",
            "## Summary\n\n[Back](#weekly-review) and [Next](#summary-1)\n\n",
            "- [x] Done\n  - [ ] Child\n- Bullet\n\n- [ ] Pending\n\n",
            "## Summary\n\n3. [x] Ordered\n",
        );
        let brief = export(rich, "brief-report", true);
        assert!(brief.contains("#let doc-title = \"Weekly review\""));
        assert!(!brief.contains("= #strong[Weekly] review"));
        assert!(brief.contains("#metadata(\"mt-title\") <mt-h-1>"));
        assert!(brief.contains("#link(<mt-h-1>)[Back]"));
        assert!(brief.contains("\n= Summary <mt-h-3>"));
        assert!(brief.contains("#link(<mt-h-3>)[Next]"));
        assert_eq!(brief.matches("#list(marker: [#mt-task(").count(), 3);
        assert!(brief.contains("- Bullet"));
        assert!(brief.contains("3. #mt-task(true) Ordered"));

        let no_cover = export(rich, "tech-doc", false);
        assert!(no_cover.contains("= #strong[Weekly] review <mt-h-1>"));
        assert!(no_cover.contains("\n== Summary <mt-h-3>"));
        let intro = "# Report\n\nIntroduction.\n\n## Details\n";
        let auto = export(intro, "formal-spec", true);
        assert!(auto.contains("#let mt-chapter-break = false"));
        assert!(auto.contains("Introduction.\n\n= Details"));
        let explicit = format!("---\nchapterBreak: true\n---\n{intro}");
        assert!(export(&explicit, "formal-spec", false).contains("#let mt-chapter-break = true"));
        for md in [
            "---\ntitleMode: keep\n---\n# Chapter",
            "---\ntitle: Different\n---\n# Chapter",
            "# Chapter\n\n# More",
            "Intro\n\n# Chapter",
            "---\ntitleMode: hide\n---\nIntro\n\n# Chapter",
        ] {
            assert!(
                export(md, "tech-doc", false).contains("\n= Chapter"),
                "{md}"
            );
        }
        let hide =
            "---\ntitleMode: hide\nshiftHeadings: false\n---\n# First\n\n## Child\n\n# Second";
        let hidden = export(hide, "formal-spec", false);
        assert!(!hidden.contains("\n= First"));
        assert!(hidden.contains("\n== Child"));
        assert!(hidden.contains("\n= Second"));
    }

    #[test]
    fn exported_documents_keep_separate_assets_and_compile_with_repeated_footnotes() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let md = r#"# Test

One[^ref] and two[^ref]. $x\cdot y$, $x^\alpha$, $a\times b$.

<p align="right"><img src="figure.svg" width="480" alt="A &amp; B" /></p>

~~~mermaid
graph LR
~~~

[^ref]: **Explanation**.
"#;
        for name in ["asset-1.svg", "mermaid-1.svg"] {
            fs::write(dir.join(name), "existing").unwrap();
        }
        let export = |name: &str, color: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5" fill="{color}"/></svg>"#
            );
            fs::write(dir.join("figure.svg"), &svg).unwrap();
            let result = run_typst_export(TypstExportRequest {
                markdown: md,
                source_dir: Some(dir),
                output_pdf_path: &dir.join(name),
                output_typ_only: true,
                template_id: "tech-doc",
                custom_templates_dir: None,
                metadata: default_metadata_for_doc(md, "Test"),
                render_mermaid: Some(&|_| Some(svg.clone())),
            })
            .unwrap();
            let paths: Vec<_> = result
                .typ_source
                .split("#image(\"")
                .skip(1)
                .map(|s| dir.join(s.split_once('"').unwrap().0))
                .collect();
            assert_eq!(paths.len(), 2, "{}", result.typ_source);
            assert!(result.typ_source.contains("#align(right)"));
            assert!(result.typ_source.contains("calc.min(360pt, size.width)"));
            assert!(result.typ_source.contains("caption: [A & B]"));
            assert_eq!(result.typ_source.matches("#strong[Explanation]").count(), 1);
            assert!(
                result
                    .typ_source
                    .contains("#footnote(mt-note-1)<mt-note-1>")
            );
            assert!(result.typ_source.contains("#footnote(<mt-note-1>)"));
            (paths, svg)
        };
        let first = export("first.typ", "red");
        assert_eq!(first, export("first.typ", "red"));
        let second = export("second.typ", "blue");
        for (paths, svg) in [first, second] {
            for path in paths {
                assert_eq!(fs::read_to_string(path).unwrap(), svg);
            }
        }
        for name in ["asset-1.svg", "mermaid-1.svg"] {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), "existing");
        }
        if let TypstAvailability::Found { path, .. } = detect_typst() {
            let pdf = dir.join("first.pdf");
            compile_typst_to_pdf(&path, &dir.join("first.typ"), &pdf).unwrap();
            assert!(fs::read(pdf).unwrap().starts_with(b"%PDF-"));
        }
    }

    #[test]
    fn compiler_escapes_typst_specials_and_renders_valid_pdf_when_typst_installed() {
        let md = r#"---
title: "MarkType 综合测试 #1"
subtitle: "Typst 出版级导出验证"
author: "MarkType Team"
---

# 第一章 文本与特殊符号

这里包含特殊符号：#井号、$美元、*星号*、_下划线_、[方括号]、@邮箱 和 <尖括号>。

支持 **加粗**、*斜体*、~~删除线~~、`行内代码("hello")` 与 [超链接](https://example.com)。

> [!TIP]
> 这是一个提示卡片，测试中文与 Typst 编译稳定性。

| 特性 | 状态 | 备注 |
| :--- | :---: | ---: |
| 即时渲染 | 完成 | #1 |
| 数学公式 | 完成 | $E = m c^2$ |

$$
\frac{a + b}{c} = \sqrt{x}
$$

```rust
fn main() {
    println!("Hello MarkType");
}
```
"#;
        let dir = tempfile::tempdir().unwrap();
        let pdf_path = dir.path().join("out.pdf");

        match detect_typst() {
            TypstAvailability::Found { .. } => {
                let res = run_typst_export(TypstExportRequest {
                    markdown: md,
                    source_dir: None,
                    output_pdf_path: &pdf_path,
                    output_typ_only: false,
                    template_id: "tech-doc",
                    custom_templates_dir: None,
                    metadata: default_metadata_for_doc(md, "Fallback"),
                    render_mermaid: None,
                })
                .expect("Typst PDF compilation should succeed");
                let bytes = fs::read(&res.output_path).unwrap();
                assert!(bytes.starts_with(b"%PDF-"), "Output is not a valid PDF");
                assert!(bytes.len() > 2000);
            }
            TypstAvailability::Missing | TypstAvailability::Checking => {
                // Still verify .typ generation cleanly
                let typ_path = dir.path().join("out.typ");
                let res = run_typst_export(TypstExportRequest {
                    markdown: md,
                    source_dir: None,
                    output_pdf_path: &typ_path,
                    output_typ_only: true,
                    template_id: "tech-doc",
                    custom_templates_dir: None,
                    metadata: default_metadata_for_doc(md, "Fallback"),
                    render_mermaid: None,
                })
                .unwrap();
                assert!(res.typ_source.contains("MarkType"));
            }
        }
    }

    #[test]
    fn typst_export_handles_empty_table_headers_unknown_math_highlights_and_placeholder_meta() {
        let md = r#"---
title: "Literal {{BODY}} Title"
---

# 表格与公式边界测试

这里有 ==高亮强调== 以及 $a # b + "str" + \myunknowncmd{x} + \text{hello world}$。

直接 URL 链接 <https://example.com/a/b> 与注释符号 // 和 /* test */ 也应安全编译。

- 外层条目
  - 紧邻内层条目

| | 第二列 |
| :--- | :--- |
| 唯一单元格 |
"#;
        let dir = tempfile::tempdir().unwrap();
        let meta = default_metadata_for_doc(md, "Fallback");
        let typ_path = dir.path().join("edge.typ");
        let res = run_typst_export(TypstExportRequest {
            markdown: md,
            source_dir: None,
            output_pdf_path: &typ_path,
            output_typ_only: true,
            template_id: "tech-doc",
            custom_templates_dir: None,
            metadata: meta.clone(),
            render_mermaid: None,
        })
        .unwrap();
        assert!(res.typ_source.contains("#highlight[高亮强调]"));
        assert!(res.typ_source.contains("table.header([], [第二列], )"));
        assert!(res.typ_source.contains("Literal {{BODY}} Title"));
        assert!(res.typ_source.contains("\"myunknowncmd\""));
        assert!(res.typ_source.contains("\"hello world\""));
        assert!(res.typ_source.contains("- 外层条目\n  - 紧邻内层条目"));

        if matches!(detect_typst(), TypstAvailability::Found { .. }) {
            let pdf_path = dir.path().join("edge.pdf");
            let pdf_res = run_typst_export(TypstExportRequest {
                markdown: md,
                source_dir: None,
                output_pdf_path: &pdf_path,
                output_typ_only: false,
                template_id: "tech-doc",
                custom_templates_dir: None,
                metadata: meta,
                render_mermaid: None,
            })
            .expect("Typst PDF with empty header, unknown math cmd, and highlight should compile");
            let bytes = fs::read(&pdf_res.output_path).unwrap();
            assert!(bytes.starts_with(b"%PDF-"));
        }
    }

    #[test]
    fn typst_export_creates_missing_parent_for_typ_only_and_escapes_math_comments() {
        let dir = tempfile::tempdir().unwrap();
        let nested_typ = dir.path().join("nested").join("dir").join("out.typ");
        let md = "Inline $a // b$ and $x /* y */ z$.\n";
        let res = run_typst_export(TypstExportRequest {
            markdown: md,
            source_dir: None,
            output_pdf_path: &nested_typ,
            output_typ_only: true,
            template_id: "tech-doc",
            custom_templates_dir: None,
            metadata: DocumentMetadata::default(),
            render_mermaid: None,
        })
        .expect("output_typ_only should create missing parent dirs");
        assert!(nested_typ.is_file());
        assert!(!res.typ_source.contains("$a //"));
        assert!(!res.typ_source.contains("$x /*"));

        if matches!(detect_typst(), TypstAvailability::Found { .. }) {
            let pdf_path = dir.path().join("nested_pdf").join("math.pdf");
            let pdf_res = run_typst_export(TypstExportRequest {
                markdown: md,
                source_dir: None,
                output_pdf_path: &pdf_path,
                output_typ_only: false,
                template_id: "tech-doc",
                custom_templates_dir: None,
                metadata: DocumentMetadata::default(),
                render_mermaid: None,
            })
            .expect("Typst PDF with // and /* inside math should compile");
            assert!(
                fs::read(&pdf_res.output_path)
                    .unwrap()
                    .starts_with(b"%PDF-")
            );
        }
    }

    #[test]
    fn all_builtin_and_custom_templates_compile_full_featured_markdown_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="180" height="80"><rect width="180" height="80" fill="#eef"/></svg>"##;
        fs::write(dir.path().join("arch.svg"), svg).unwrap();
        fs::write(dir.path().join("badge.svg"), svg).unwrap();

        let custom_dir = dir.path().join("custom_tpls");
        fs::create_dir_all(&custom_dir).unwrap();
        fs::write(
            custom_dir.join("minimal.typ"),
            "#set page(paper: \"{{PAPER}}\", margin: {{PAGE_MARGIN}})\n// print={{PRINT_FRIENDLY}}\n= {{DOC_TITLE}}\n{{BODY}}\n",
        )
        .unwrap();

        let md = r#"---
title: "出版排版全面验证"
subtitle: "副标题与元数据测试"
paper: Letter
margin: 2.2cm 2.4cm
printFriendly: true
---

# 第一章 核心排版

正文包含 **中文粗体**、*中文楷体强调*、==自定义高亮==、[外部链接](https://example.com) 以及内联图标 ![ok](badge.svg) 与脚注[^n1]。

![系统架构图](arch.svg)

> [!WARNING]
> 风险提示卡片内容。

> 普通引用段落。

---

| 编号 | 模块 | 详细职责说明 |
| :--- | :---: | :--- |
| 01 | ![b](badge.svg) 引擎 | 负责将 Markdown 语法树编译为语义化 Typst 标记并交由模板统一控制版式。 |
| 02 | 模板 | 提供字体回退、三线表、封面与页码分区。 |

## 二级标题

### 三级标题

#### 四级无编号标题

##### 五级标题

###### 六级标题

# 第二章 代码与列表

1. 第一项
2. 第二项

```rust
fn render() -> &'static str {
    "dark & print friendly"
}
```

[^n1]: 脚注详细说明文字。
"#;

        let mut meta = default_metadata_for_doc(md, "Fallback");
        // Verify empty author and print-friendly mode across all templates.
        meta.author.clear();

        let has_typst = matches!(detect_typst(), TypstAvailability::Found { .. });
        for tpl_id in list_templates(None)
            .iter()
            .map(|t| t.id.as_str())
            .chain(["file:minimal"])
        {
            let ext = if has_typst { "pdf" } else { "typ" };
            let out_path = dir
                .path()
                .join(format!("out-{}.{ext}", tpl_id.replace(':', "_")));
            let res = run_typst_export_localized(
                TypstExportRequest {
                    markdown: md,
                    source_dir: Some(dir.path()),
                    output_pdf_path: &out_path,
                    output_typ_only: !has_typst,
                    template_id: tpl_id,
                    custom_templates_dir: Some(&custom_dir),
                    metadata: meta.clone(),
                    render_mermaid: None,
                },
                false,
            )
            .unwrap_or_else(|e| panic!("template {tpl_id} failed: {e}"));

            assert!(res.typ_source.contains("\"us-letter\""));
            assert!(res.typ_source.contains("(x: 2.4cm, y: 2.2cm)"));
            assert!(
                res.typ_source.contains("#let mt-print = true")
                    || res.typ_source.contains("// print=true")
            );
            assert!(res.typ_source.contains("#box[#image("));
            assert!(res.typ_source.contains("caption: [系统架构图]"));
            assert!(res.typ_source.contains("#line(length: 100%)"));
            if has_typst {
                assert!(fs::read(&res.output_path).unwrap().starts_with(b"%PDF-"));
                assert_eq!(
                    res.warning_count, 0,
                    "unexpected warnings for {tpl_id}: {:?}",
                    res.logs
                );
            }
        }
    }

    #[test]
    fn round2_optimizations_cover_derived_templates_empty_toc_anchors_tasks_and_clamping() {
        let dir = tempfile::tempdir().unwrap();
        let tall_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="2400"><rect width="300" height="2400" fill="#def"/></svg>"##;
        fs::write(dir.path().join("tall.svg"), tall_svg).unwrap();

        let custom_dir = dir.path().join("custom_tpls");
        fs::create_dir_all(&custom_dir).unwrap();
        // Derived custom template copied from built-in tech-doc using `mt-*` bindings.
        let derived_src = include_str!("../../../assets/templates/tech-doc/template.typ")
            .replace("#C85A32", "#2B5B84");
        fs::write(custom_dir.join("derived-tech.typ"), derived_src).unwrap();
        // Minimal custom template without `mt-*` bindings.
        fs::write(
            custom_dir.join("bare.typ"),
            "#set page(margin: 20mm)\n{{BODY}}\n",
        )
        .unwrap();

        let has_typst = matches!(detect_typst(), TypstAvailability::Found { .. });

        // 1. Heading-less short memo with show_toc = true must compile cleanly with no TOC page.
        let memo_md = "---\ntitle: \"简短备忘\"\nshowCover: false\nshowToc: true\n---\n\n仅有正文段落，没有任何章节标题。\n";
        let memo_meta = default_metadata_for_doc(memo_md, "Memo");
        let memo_res = run_typst_export_localized(
            TypstExportRequest {
                markdown: memo_md,
                source_dir: Some(dir.path()),
                output_pdf_path: &dir
                    .path()
                    .join(if has_typst { "memo.pdf" } else { "memo.typ" }),
                output_typ_only: !has_typst,
                template_id: "tech-doc",
                custom_templates_dir: Some(&custom_dir),
                metadata: memo_meta,
                render_mermaid: None,
            },
            false,
        )
        .unwrap();
        assert!(
            memo_res
                .typ_source
                .contains("query(heading.where(outlined: true))")
        );
        if has_typst {
            assert_eq!(memo_res.warning_count, 0, "{:?}", memo_res.logs);
            let pdf_str =
                String::from_utf8_lossy(&fs::read(&memo_res.output_path).unwrap()).into_owned();
            // No outline was rendered; single body page.
            assert!(
                !pdf_str.contains("/Title (目录)"),
                "unexpected TOC in headingless PDF"
            );
        }

        // 2. Full test: derived template, internal heading anchors, task checkboxes,
        //    compact 2-col table, tall SVG, wide display math, and extended metadata.
        let rich_md = r#"---
title: "这是一个非常非常长的工程规范主标题用于测试封面不两端对齐以及页眉单行省略截断效果"
subtitle: "副标题验证"
author: "Alice, Bob"
version: "v2.4.0"
org: "MarkType 工程部"
status: "正式发布"
---

## 概览 Section

跳至 [Repeat Section](#repeat-section-1) 或 [概览 Section](#概览-section) 或 [无效锚点](#missing-anchor)。

- [ ] 待办任务 `☐ raw`
- [x] 已完成任务

| 参数 | 值 |
| :--- | :--- |
| 模式 | 紧凑 |

![超长竖图](tall.svg)

$$
a_1 + a_2 + a_3 + a_4 + a_5 + a_6 + a_7 + a_8 + a_9 + a_{10} + a_{11} + a_{12} + a_{13} + a_{14} + a_{15} + a_{16} + a_{17} + a_{18} = 0
$$

## Repeat Section

First occurrence.

## Repeat Section

Second occurrence target.
"#;
        let rich_meta = default_metadata_for_doc(rich_md, "Rich");
        assert_eq!(rich_meta.version, "v2.4.0");
        assert_eq!(rich_meta.organization, "MarkType 工程部");
        assert_eq!(rich_meta.status, "正式发布");

        for tpl_id in ["formal-spec", "file:derived-tech", "file:bare"] {
            let ext = if has_typst { "pdf" } else { "typ" };
            let out_path = dir
                .path()
                .join(format!("r2-{}.{ext}", tpl_id.replace(':', "_")));
            let res = run_typst_export_localized(
                TypstExportRequest {
                    markdown: rich_md,
                    source_dir: Some(dir.path()),
                    output_pdf_path: &out_path,
                    output_typ_only: !has_typst,
                    template_id: tpl_id,
                    custom_templates_dir: Some(&custom_dir),
                    metadata: rich_meta.clone(),
                    render_mermaid: None,
                },
                false,
            )
            .unwrap_or_else(|e| panic!("template {tpl_id} failed: {e}"));

            assert!(res.typ_source.contains("#link(<mt-h-1>)["));
            assert!(res.typ_source.contains("#link(<mt-h-3>)["));
            assert!(res.typ_source.contains("#link(\"#missing-anchor\")["));
            assert!(res.typ_source.contains("= 概览 Section <mt-h-1>"));
            assert!(res.typ_source.contains("= Repeat Section <mt-h-3>"));
            assert!(res.typ_source.contains("marker: [#mt-task(false)]"));
            assert!(res.typ_source.contains("marker: [#mt-task(true)]"));
            assert!(res.typ_source.contains("[待办任务"));
            assert!(res.typ_source.contains("[已完成任务"));
            assert!(res.typ_source.contains("columns: (auto, auto)"));
            assert!(res.typ_source.contains("#raw(\"☐ raw\")"));
            if tpl_id != "file:bare" {
                assert!(res.typ_source.contains("v2.4.0"));
                assert!(res.typ_source.contains("MarkType 工程部"));
                assert!(res.typ_source.contains("正式发布"));
            }
            if has_typst {
                assert!(fs::read(&res.output_path).unwrap().starts_with(b"%PDF-"));
                assert_eq!(
                    res.warning_count, 0,
                    "unexpected warnings for {tpl_id}: {:?}",
                    res.logs
                );
            }
        }
    }
}
