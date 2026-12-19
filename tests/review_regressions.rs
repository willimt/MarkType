//! Regression tests across editing, recovery, storage and publishing.

use marktype::export::{
    html::{HtmlExportOptions, export_to_html, latex_to_mathml},
    typst::{
        TypstExportRequest,
        compiler::{compile_markdown_to_typst, latex_to_typst_math},
        default_metadata_for_doc, run_typst_export,
    },
};
use marktype::prose_engine::ProseEngine;
use marktype::search::SearchOptions;
use marktype::session::{
    MAX_RECOVERY_BYTES, OrderedSessionWriter, RecoveryDoc, RecoveryJournal, load_recovery_journal,
};
use marktype::storage::{
    MAX_DOC_BYTES, read_markdown_file, save_markdown_guarded, write_atomic_file,
};
use std::{fs, path::Path};

fn replace_text(md: &str, query: &str, replacement: &str) -> String {
    let mut engine = ProseEngine::from_markdown(md);
    let ranges = engine
        .find_visual_matches(&SearchOptions::default(), false, query)
        .unwrap();
    assert_eq!(ranges.len(), 1);
    assert!(engine.replace_visual_matches(&ranges, replacement));
    engine.to_markdown()
}

#[test]
fn replacing_before_an_inline_image_preserves_it() {
    let result = replace_text("前![示意](foo.jpg)后", "前", "新");
    assert_eq!(result.trim(), "新![示意](foo.jpg)后");
}

#[test]
fn editing_an_ordered_task_keeps_both_checkbox_states() {
    let result = replace_text("1. [x] Done\n2. [ ] Later\n", "Done", "Updated");
    assert_eq!(result.trim(), "1. [x] Updated\n2. [ ] Later");
}

#[test]
fn several_large_drafts_do_not_block_backups_of_a_small_note() {
    let temp = tempfile::tempdir().unwrap();
    let writer = OrderedSessionWriter::new(temp.path().to_owned());
    let mut journal = RecoveryJournal {
        generation: 1,
        docs: (0..3)
            .map(|id| RecoveryDoc {
                id,
                content: ["a", "b", "c"][id].repeat(22 * 1024 * 1024),
                dirty: true,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    journal.docs.push(RecoveryDoc {
        id: 3,
        content: "草稿".into(),
        dirty: true,
        ..Default::default()
    });
    assert!(writer.write_if_newer(journal).unwrap());
    drop(writer);
    let writer = OrderedSessionWriter::new(temp.path().to_owned());
    let mut warnings = Vec::new();
    let mut journal = writer.restore(&mut warnings).unwrap().unwrap();
    assert!(warnings.is_empty());
    assert_eq!(journal.docs[3].content, "草稿");
    journal.generation += 1;
    journal.docs[3].content.push_str("继续");
    assert!(writer.write_if_newer(journal).unwrap());
    let saved = load_recovery_journal(temp.path()).unwrap().unwrap();
    assert_eq!(saved.docs.len(), 4);
    assert_eq!(saved.docs[3].content, "草稿继续");
    for (id, ch) in ["a", "b", "c"].iter().enumerate() {
        assert_eq!(saved.docs[id].content, ch.repeat(22 * 1024 * 1024));
    }
}

#[test]
fn recovery_rejects_an_oversized_document_as_one_atomic_batch() {
    let temp = tempfile::tempdir().unwrap();
    let writer = OrderedSessionWriter::new(temp.path().to_owned());
    let journal = RecoveryJournal {
        generation: 1,
        docs: vec![
            RecoveryDoc {
                content: "keep".into(),
                dirty: true,
                ..Default::default()
            },
            RecoveryDoc {
                content: "a".repeat(MAX_RECOVERY_BYTES + 1),
                dirty: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert!(writer.write_if_newer(journal).is_err());
    assert!(load_recovery_journal(temp.path()).unwrap().is_none());
}

#[test]
fn save_must_leave_a_readable_document() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("doc.md");
    let before = write_atomic_file(&path, b"original").unwrap();
    let text = "a".repeat(MAX_DOC_BYTES as usize + 1);
    let result = save_markdown_guarded(&path, &text, Some(&before));
    let reopened = read_markdown_file(&path).expect("保存后应能在编辑器内打开");
    assert!(matches!(
        result,
        Err(marktype::storage::StorageError::TooLarge { .. })
    ));
    assert_eq!(reopened.text, "original");
    assert!(matches!(
        marktype::storage::save_as_new_file(&path, &text, true),
        Err(marktype::storage::StorageError::TooLarge { .. })
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
}

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"/></svg>"#;

#[test]
fn typst_source_export_preserves_existing_neighbor_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::write(dir.join("figure.svg"), SVG).unwrap();
    let neighbor = dir.join("asset-1.svg");
    fs::write(&neighbor, "existing").unwrap();
    let md = "![图](figure.svg)";
    let _result = run_typst_export(TypstExportRequest {
        markdown: md,
        source_dir: Some(dir),
        output_pdf_path: &dir.join("a.typ"),
        output_typ_only: true,
        template_id: "tech-doc",
        custom_templates_dir: None,
        metadata: default_metadata_for_doc(md, "A"),
        render_mermaid: None,
    });
    // 改用唯一资源名或明确拒绝冲突均可，原文件必须保留。
    assert_eq!(fs::read_to_string(neighbor).unwrap(), "existing");
}

fn styled_image(dir: &Path) -> String {
    fs::write(dir.join("figure.svg"), SVG).unwrap();
    let mut engine = ProseEngine::from_markdown("");
    assert!(engine.insert_image("figure.svg", "图例"));
    assert!(engine.set_image_align(1, Some("center")));
    assert!(engine.set_image_width(1, Some(480)));
    engine.to_markdown()
}

fn html(md: &str, dir: Option<&Path>) -> String {
    export_to_html(
        md,
        HtmlExportOptions {
            title: "Review",
            palette: Default::default(),
            light_print: false,
            show_toc: true,
            english: false,
            base_dir: dir,
            inline_local_images: true,
            highlight_code: None,
            render_mermaid: None,
        },
    )
}

#[test]
fn html_keeps_a_resized_image() {
    let dir = tempfile::tempdir().unwrap();
    let md = styled_image(dir.path());
    let result = html(&md, Some(dir.path()));
    assert!(
        result.contains("<img ") && !result.contains("&lt;img "),
        "{md}"
    );
}

#[test]
fn typst_keeps_a_resized_image() {
    let dir = tempfile::tempdir().unwrap();
    let md = styled_image(dir.path());
    let compiled = compile_markdown_to_typst(&md, Some(dir.path()), dir.path(), false, None);
    assert!(
        compiled.body.contains("#image("),
        "{md} -> {}",
        compiled.body
    );
}

#[test]
fn typst_math_separates_variable_and_operator() {
    let tokens = |s| {
        latex_to_typst_math(s)
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(tokens(r"x\cdot y"), tokens(r"x \cdot y"));
}

#[test]
fn mathml_handles_unbraced_superscript_command() {
    assert_eq!(
        latex_to_mathml(r"x^\alpha", false),
        latex_to_mathml(r"x^{\alpha}", false)
    );
}

#[test]
fn html_heading_matches_authored_fragment() {
    let result = html("# Sec\n\n[Jump](#sec)", None);
    let (prefix, _) = result.split_once(">Jump</a>").unwrap();
    let fragment = prefix
        .rsplit_once("href=\"#")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    assert!(
        result.contains(&format!("id=\"{fragment}\"")),
        "找不到目标 #{fragment}"
    );
}

fn undo_sequence(cancel_composition: bool) -> Vec<String> {
    let mut editor = ProseEngine::from_markdown("foo");
    assert!(editor.set_text_selection(1, 1));
    assert!(editor.insert_text("A"));
    editor.close_history();
    assert!(editor.insert_text("B"));
    editor.close_history();
    assert!(editor.select_all());
    if cancel_composition {
        editor.set_preedit("pin");
        editor.cancel_preedit();
    }
    let mut states = vec![editor.doc().text_content()];
    for _ in 0..2 {
        assert!(editor.undo());
        states.push(editor.doc().text_content());
    }
    states
}

#[test]
fn cancelling_ime_after_select_all_preserves_previous_undo_steps() {
    let baseline = undo_sequence(false);
    assert_eq!(baseline, ["ABfoo", "Afoo", "foo"]);
    assert_eq!(undo_sequence(true), baseline);
}
