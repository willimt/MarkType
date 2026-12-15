//! Regenerate offline gallery previews from the real export pipeline.
//! cargo run --locked --no-default-features --example render_template_samples
use marktype::export::typst::{
    TypstExportRequest, default_metadata_for_doc, run_typst_export_localized,
    runner::{TypstAvailability, detect_typst},
    templates::{TemplateConfig, list_templates},
};
use std::{fs, path::Path, process::Command};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let TypstAvailability::Found { path, .. } = detect_typst() else {
        return Err("Typst CLI is required to regenerate the gallery".into());
    };
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/template-samples");
    for tpl in list_templates(None) {
        let dir = out.join(&tpl.id);
        fs::create_dir_all(&dir)?;
        for lang in ["zh", "en"] {
            let doc = fs::read_to_string(out.join(format!("{lang}.md")))?;
            for kind in ["cover", "body"] {
                let dest = dir.join(format!("{lang}-{kind}.png"));
                render(&tpl, &path, &doc, lang == "en", kind == "cover", &dest)?;
                println!("{}", dest.display());
            }
        }
    }
    Ok(())
}

fn render(
    tpl: &TemplateConfig,
    typst: &Path,
    doc: &str,
    english: bool,
    cover: bool,
    dest: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("sample.typ");
    let mut meta = default_metadata_for_doc(doc, "MarkType");
    meta.show_cover = cover || tpl.defaults.show_cover;
    meta.show_toc = false;
    meta.shift_headings = tpl.defaults.shift_headings;
    let page = if !cover && meta.show_cover { "2" } else { "1" };
    let result = run_typst_export_localized(
        TypstExportRequest {
            markdown: doc,
            source_dir: None,
            output_pdf_path: &source,
            output_typ_only: true,
            template_id: &tpl.id,
            custom_templates_dir: None,
            metadata: meta,
            render_mermaid: None,
        },
        english,
    )?;
    if result.warning_count > 0 {
        return Err(format!("{}: {:?}", tpl.id, result.logs).into());
    }
    let png = dir.path().join("page.png");
    let output = Command::new(typst)
        .args(["compile", "--ppi", "99", "--pages", page])
        .arg(&source)
        .arg(&png)
        .output()?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(format!("{}: {}", tpl.id, String::from_utf8_lossy(&output.stderr)).into());
    }
    fs::copy(png, dest)?;
    Ok(())
}
