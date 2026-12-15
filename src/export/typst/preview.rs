//! On-demand physical pages from the same Typst source as the PDF export.
use super::{
    DocumentMetadata, MermaidHook, TempDirGuard, TypstAvailability, TypstExportRequest,
    detect_typst, run_selected_export, temporary_build_dir,
};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) struct PreviewDocument {
    dir: PathBuf,
    _guard: TempDirGuard,
    binary: PathBuf,
    conversion_warnings: usize,
    english: bool,
}

pub(crate) struct PreviewPage {
    pub png: Vec<u8>,
    pub aspect: f32,
    pub total: usize,
    pub warnings: usize,
}

impl PreviewDocument {
    /// Freeze the template, text and copied assets for all pages in this preview.
    pub fn prepare(
        markdown: &str,
        source_dir: Option<&Path>,
        selection: (&str, Option<&Path>),
        custom_templates_dir: Option<&Path>,
        metadata: DocumentMetadata,
        render_mermaid: Option<MermaidHook<'_>>,
        english: bool,
    ) -> Result<Self, String> {
        let TypstAvailability::Found { path: binary, .. } = detect_typst() else {
            return Err(if english {
                "Typst not found"
            } else {
                "未找到 Typst"
            }
            .into());
        };
        let (dir, guard) = temporary_build_dir()?;
        let (template_id, expected_source) = selection;
        let result = run_selected_export(
            TypstExportRequest {
                markdown,
                source_dir,
                template_id,
                custom_templates_dir,
                metadata,
                render_mermaid,
                output_pdf_path: &dir.join("main.typ"),
                output_typ_only: true,
            },
            english,
            expected_source,
        )?;
        Ok(Self {
            dir,
            _guard: guard,
            binary,
            conversion_warnings: result.warning_count,
            english,
        })
    }

    pub fn render(
        &mut self,
        page: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<PreviewPage, String> {
        if page == 0 || cancelled() {
            return Err("Preview cancelled".into());
        }
        let log = self.dir.join("preview.log");
        let mut cmd = Command::new(&self.binary);
        cmd.args([
            "compile",
            "--pages",
            &page.to_string(),
            "--ppi",
            "132",
            "--jobs",
            "2",
            "--diagnostic-format",
            "short",
        ])
        .arg(self.dir.join("main.typ"))
        .arg(self.dir.join("page-{p}-of-{t}.png"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).map_err(|e| e.to_string())?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if !cancelled() && start.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Err(e) = result {
                        return Err(e.to_string());
                    }
                    return Err(if self.english {
                        "Preview timed out or was cancelled."
                    } else {
                        "预览已超时或取消。"
                    }
                    .into());
                }
            }
        };
        let mut bytes = Vec::new();
        fs::File::open(log)
            .and_then(|f| f.take(8192).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        let stderr = String::from_utf8_lossy(&bytes);
        if !status.success() {
            return Err(if stderr.trim().is_empty() {
                format!("Typst ({status})")
            } else {
                stderr.into_owned()
            });
        }

        // {t} reports all physical pages, including covers and numbering resets.
        let prefix = format!("page-{page}-of-");
        for file in fs::read_dir(&self.dir)
            .map_err(|e| e.to_string())?
            .flatten()
        {
            let name = file.file_name();
            let Some(total) = name
                .to_str()
                .and_then(|s| s.strip_prefix(&prefix))
                .and_then(|s| s.strip_suffix(".png"))
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|&n| n >= page)
            else {
                continue;
            };
            let mut png = Vec::new();
            fs::File::open(file.path())
                .and_then(|f| f.take(16 * 1024 * 1024 + 1).read_to_end(&mut png))
                .map_err(|e| e.to_string())?;
            let _ = fs::remove_file(file.path());
            let Some(aspect) = checked_aspect(&png) else {
                return Err(if self.english {
                    "The preview image is too large or invalid."
                } else {
                    "预览图过大或格式无效。"
                }
                .into());
            };
            return Ok(PreviewPage {
                png,
                aspect,
                total,
                warnings: self.conversion_warnings
                    + stderr
                        .lines()
                        .filter(|line| line.contains("warning:"))
                        .count(),
            });
        }
        Err(if self.english {
            "Typst did not produce the requested page."
        } else {
            "Typst 未生成所请求的页面。"
        }
        .into())
    }
}

// Limit both encoded and decoded image sizes before handing custom templates to GPUI.
fn checked_aspect(png: &[u8]) -> Option<f32> {
    if png.len() > 16 * 1024 * 1024 || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return None;
    }
    let w = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    ((1..=8192).contains(&w) && (1..=8192).contains(&h) && w * h <= 12_000_000)
        .then(|| w as f32 / h as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unbounded_preview_dimensions() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        assert!(checked_aspect(&png).is_none());
        png.extend(u32::MAX.to_be_bytes());
        png.extend(u32::MAX.to_be_bytes());
        assert!(checked_aspect(&png).is_none());
    }

    #[test]
    fn preview_pages_follow_real_pagination_and_clean_up() {
        if detect_typst() == TypstAvailability::Missing {
            return;
        }
        let md = "# One\n\nFirst section.\n\n# Two\n\nLast section.";
        let mut meta = super::super::default_metadata_for_doc(md, "Test");
        meta.chapter_break = Some(true);
        let mut preview =
            PreviewDocument::prepare(md, None, ("tech-doc", None), None, meta, None, true).unwrap();
        let dir = preview.dir.clone();
        let first = preview.render(1, || false).unwrap();
        assert_eq!(first.total, 4);
        assert!(first.aspect > 0.70 && first.aspect < 0.71);
        assert_eq!(first.warnings, 0);
        let last = preview.render(first.total, || false).unwrap();
        assert_eq!(last.total, first.total);
        assert_ne!(last.png, first.png);
        assert!(preview.render(2, || true).is_err());
        assert!(
            !fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .any(|f| f.path().extension().is_some_and(|s| s == "png"))
        );
        drop(preview);
        assert!(!dir.exists());
    }
}
