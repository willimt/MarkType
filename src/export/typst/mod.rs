//! End-to-end Markdown -> Typst -> PDF export pipeline.

pub mod compiler;
pub mod frontmatter;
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
        show_cover: fm.show_cover.unwrap_or(true),
        show_toc: fm.show_toc.unwrap_or(true),
        toc_depth: fm.toc_depth.unwrap_or(2),
        shift_headings: fm.shift_headings.unwrap_or(true),
    }
}

pub fn find_template<'a>(list: &'a [TemplateConfig], id: &str) -> Option<&'a TemplateConfig> {
    list.iter().find(|t| t.id == id).or_else(|| list.first())
}

struct TempDirGuard(Option<PathBuf>);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

pub fn run_typst_export(req: TypstExportRequest<'_>) -> Result<TypstExportResult, String> {
    run_typst_export_localized(req, false)
}

/// Use the selected publishing language for the template's fixed labels.
pub fn run_typst_export_localized(
    req: TypstExportRequest<'_>,
    english: bool,
) -> Result<TypstExportResult, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TYPST_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let all_templates = list_templates(req.custom_templates_dir);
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
        let seq = TYPST_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "marktype-typst-{}-{}-{seq}",
            std::process::id(),
            chrono::Local::now().timestamp_millis()
        ));
        fs::create_dir(&dir).map_err(|e| format!("Failed to create temp build dir: {e}"))?;
        let guard = TempDirGuard(Some(dir.clone()));
        (dir, guard)
    };

    let compiled = compiler::compile_markdown_to_typst_localized(
        req.markdown,
        req.source_dir,
        &work_dir,
        req.metadata.shift_headings,
        req.render_mermaid,
        english,
    );
    let mut logs = compiled.warnings;

    let full_typ = apply_template_localized(template, &req.metadata, &compiled.body, english);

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

    let compiler_logs = compile_typst_to_pdf(&typst_bin, &main_typ, req.output_pdf_path)?;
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
            TypstAvailability::Missing => {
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
        assert!(res.typ_source.contains("#text(weight: \"bold\")[]"));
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
}
