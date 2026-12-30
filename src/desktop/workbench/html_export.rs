//! One snapshot of the HTML settings for disk, clipboard and browser output.
use super::publish::ExportDocument;
use crate::desktop::export_dialog::ExportDialogState;
use crate::desktop::export_dialog::html::HtmlTheme;
use crate::desktop::highlight::highlight_html;
use crate::desktop::mermaid_preview::render_mermaid_svg;
use crate::desktop::theme::Palette;
use crate::export::html::{HtmlExportOptions, HtmlExportResult, HtmlFile, export_html};
use crate::storage::write_atomic_file;
use std::io::Write;
use std::path::Path;
use tempfile::TempPath;

pub(super) enum HtmlOutput {
    Browser(TempPath),
    Clipboard(String),
}

pub(super) struct HtmlJob {
    title: String,
    palette: Palette,
    plain_print: bool,
    english: bool,
    show_toc: bool,
    inline_images: bool,
}

impl HtmlJob {
    pub(super) fn new(state: &ExportDialogState, editor: Palette, english: bool) -> Self {
        let theme = HtmlTheme::resolve(
            editor,
            state.html_theme_id.as_deref(),
            state.html_light_print,
        );
        Self {
            title: state.metadata.title.clone(),
            palette: theme.palette,
            plain_print: theme.plain_print,
            english,
            show_toc: state.html_show_toc,
            inline_images: state.inline_html_images,
        }
    }

    fn render(&self, source: &ExportDocument, output: Option<HtmlFile<'_>>) -> HtmlExportResult {
        let highlight = |lang: &str, code: &str| highlight_html(lang, code, self.palette.dark);
        let mermaid = |code: &str| render_mermaid_svg(code, self.palette).map(|(svg, _, _)| svg);
        // A merged manuscript lives in a temporary folder. Never generate
        // relative links back to it or mutate the single-document preference.
        let merged = source.is_merged();
        export_html(
            source.markdown(),
            HtmlExportOptions {
                title: &self.title,
                palette: self.palette.to_export(),
                light_print: self.plain_print,
                english: self.english,
                base_dir: source.base_dir(),
                inline_local_images: merged || self.inline_images,
                show_toc: self.show_toc,
                highlight_code: Some(&highlight),
                render_mermaid: Some(&mermaid),
            },
            if merged { None } else { output },
        )
    }

    pub(super) fn write(
        &self,
        source: &ExportDocument,
        dest: &Path,
    ) -> Result<(Vec<String>, usize), String> {
        let report = self.render(
            source,
            Some(HtmlFile {
                path: dest,
                preview: false,
            }),
        );
        write_atomic_file(dest, report.html.as_bytes()).map_err(|e| e.to_string())?;
        let mut logs = report.warnings;
        let count = logs.len();
        logs.push(dest.display().to_string());
        Ok((logs, count))
    }

    pub(super) fn preview_or_copy(
        &self,
        source: &ExportDocument,
        browser: bool,
    ) -> std::io::Result<(HtmlOutput, Vec<String>)> {
        if !browser {
            let report = self.render(source, None);
            return Ok((HtmlOutput::Clipboard(report.html), report.warnings));
        }
        // A fixed temporary name allowed other windows to overwrite the preview.
        // Keep the file only for the lifetime of this window's latest preview.
        let mut file = tempfile::Builder::new()
            .prefix("marktype-preview-")
            .suffix(".html")
            .tempfile()?;
        let report = self.render(
            source,
            Some(HtmlFile {
                path: file.path(),
                preview: true,
            }),
        );
        file.write_all(report.html.as_bytes())?;
        Ok((HtmlOutput::Browser(file.into_temp_path()), report.warnings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::theme::THEME_FAMILIES;

    fn document(markdown: &str) -> ExportDocument {
        ExportDocument::Tab {
            path: None,
            base: None,
            source: markdown.to_owned(),
        }
    }

    #[test]
    fn selected_theme_survives_print_mode_in_all_three_outputs() {
        let mut state = ExportDialogState::default();
        let theme = &THEME_FAMILIES[3];
        let doc = document("# Test");
        state.html_theme_id = Some(theme.id.into());
        let dark = HtmlJob::new(&state, theme.dark, true);
        assert!(dark.render(&doc, None).html.contains("color-scheme: dark;"));
        state.html_light_print = true;
        let light = HtmlJob::new(&state, theme.dark, true);
        let (HtmlOutput::Clipboard(html), warnings) = light.preview_or_copy(&doc, false).unwrap()
        else {
            panic!("expected clipboard HTML");
        };
        assert!(warnings.is_empty());
        assert!(html.contains(&format!("--bg: #{:06X};", theme.light.paper)));
        assert!(html.contains("color-scheme: light;"));
        let out = tempfile::tempdir().unwrap();
        let saved = out.path().join("笔记 1.html");
        light.write(&doc, &saved).unwrap();
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), html);
        let (HtmlOutput::Browser(preview), warnings) = light.preview_or_copy(&doc, true).unwrap()
        else {
            panic!("expected a browser preview");
        };
        assert!(warnings.is_empty());
        assert_eq!(std::fs::read_to_string(preview).unwrap(), html);
        state.html_theme_id = None;
        let print = HtmlJob::new(&state, theme.dark, true);
        assert!(print.render(&doc, None).html.contains("--bg: #FFFFFF;"));
    }

    #[test]
    fn a_linked_document_can_be_previewed_from_the_system_temp_folder() {
        let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons");
        let source = ExportDocument::Tab {
            path: None,
            base: Some(icons.clone()),
            source: "![Logo](marktype.svg)".into(),
        };
        let mut state = ExportDialogState::default();
        state.inline_html_images = false;
        let job = HtmlJob::new(&state, THEME_FAMILIES[0].light, true);
        let (HtmlOutput::Browser(preview), warnings) = job.preview_or_copy(&source, true).unwrap()
        else {
            panic!("expected browser preview");
        };
        assert!(warnings.is_empty(), "{warnings:?}");
        let html = std::fs::read_to_string(&preview).unwrap();
        let path = html
            .split_once(r#"<img src=""#)
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        if icons.canonicalize().unwrap().components().next()
            == preview.canonicalize().unwrap().components().next()
        {
            assert!(path.ends_with("marktype.svg"));
            assert!(!path.contains(':') && !path.starts_with('/'));
        } else {
            assert!(path.starts_with("data:image/svg+xml;base64,"));
        }
        assert!(
            job.render(&source, None)
                .html
                .contains(r#"src="marktype.svg""#)
        );
    }

    #[test]
    fn preview_and_clipboard_report_the_same_missing_images_as_save() {
        let job = HtmlJob::new(&ExportDialogState::default(), THEME_FAMILIES[0].light, true);
        let root = tempfile::tempdir().unwrap();
        let doc = ExportDocument::Tab {
            path: None,
            base: Some(root.path().to_owned()),
            source: "![Missing](missing.png)".to_owned(),
        };
        let (logs, count) = job.write(&doc, &root.path().join("note.html")).unwrap();
        assert_eq!(count, 1);
        assert!(logs[0].contains("missing.png"));
        for browser in [false, true] {
            let (_, warnings) = job.preview_or_copy(&doc, browser).unwrap();
            assert_eq!(warnings, logs[..count]);
        }
    }

    #[test]
    fn merged_documents_never_depend_on_their_staging_folder() {
        use crate::export::publish::MergedDocument;
        use std::sync::Arc;

        let directory = tempfile::Builder::new()
            .prefix("staging-folder-")
            .tempdir()
            .unwrap();
        std::fs::write(directory.path().join("map.svg"), "<svg/>").unwrap();
        let source = "![Map](map.svg) [Link](related.md) ![Missing](lost.png)";
        let merged = ExportDocument::Merged(Arc::new(MergedDocument {
            source: Arc::from(source),
            directory,
            inputs: vec![],
            chapters: 2,
            warnings: vec![],
        }));
        let mut state = ExportDialogState::default();
        let palette = THEME_FAMILIES[0].light;
        state.inline_html_images = false;
        let job = HtmlJob::new(&state, palette, true);
        let output = tempfile::tempdir().unwrap();
        let report = job.render(
            &merged,
            Some(HtmlFile {
                path: &output.path().join("merged.html"),
                preview: false,
            }),
        );
        assert_eq!(report.warnings.len(), 1);
        assert!(report.html.contains("data:image/svg+xml;base64,PHN2Zy8+"));
        assert!(report.html.contains("Image unavailable · Missing"));
        assert!(!report.html.contains("staging-folder-"));
        let single = job.render(&document(source), None);
        assert!(single.html.contains(r#"src="map.svg""#));
    }

    #[test]
    fn browser_previews_are_private_to_the_window_and_cleaned_up() {
        let job = HtmlJob::new(&ExportDialogState::default(), THEME_FAMILIES[0].light, true);
        let preview = |text: &str| {
            let (HtmlOutput::Browser(file), warnings) =
                job.preview_or_copy(&document(text), true).unwrap()
            else {
                panic!("expected preview");
            };
            assert!(warnings.is_empty());
            file
        };
        let first = preview("First note");
        let second = preview("Second note");
        let path = first.to_path_buf();
        assert_ne!(path, second.to_path_buf());
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("First note")
        );
        drop(first);
        assert!(!path.exists());
        assert!(second.is_file());
    }
}
