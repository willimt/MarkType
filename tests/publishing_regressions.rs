//! Cross-format checks for content that used to change or disappear on export.
use marktype::export::{
    html::{HtmlExportOptions, export_to_html_with_report, latex_to_mathml},
    typst::{
        compiler::{compile_markdown_to_typst, latex_to_typst_math},
        default_metadata_for_doc,
        templates::{apply_template, list_templates},
    },
};
use std::{fs, path::Path};

fn options(dir: &Path) -> HtmlExportOptions<'_> {
    HtmlExportOptions {
        title: "Test",
        palette: Default::default(),
        light_print: false,
        english: true,
        base_dir: Some(dir),
        inline_local_images: true,
        highlight_code: None,
        render_mermaid: None,
    }
}

#[test]
fn html_block_keeps_visible_text_in_order_without_copying_executable_markup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let md = r#"Before

<div onclick="BAD">
  <p>IMPORTANTCLAUSE &amp; #read("private")</p>
  <!-- BAD -->
  <script>BAD</script>
  <style>BAD</style>
  <p>SECONDCLAUSE</p>
</div>

After"#;
    let result = export_to_html_with_report(md, options(dir), &dir.join("out.html"));
    let compiled = compile_markdown_to_typst(md, Some(dir), dir, false, None);
    for output in [&result.html, &compiled.body] {
        let mut rest = output.as_str();
        for fragment in ["Before", "IMPORTANTCLAUSE", "SECONDCLAUSE", "After"] {
            rest = rest
                .split_once(fragment)
                .expect("missing or misplaced paragraph")
                .1;
        }
        assert!(!output.contains("BAD"));
    }
    assert!(result.html.contains("IMPORTANTCLAUSE &amp; #read("));
    assert!(!result.html.contains("&lt;div"));
    assert!(
        compiled
            .body
            .contains(r#"IMPORTANTCLAUSE & \#read("private")"#)
    );
}

#[test]
fn media_fallback_keeps_text_and_identifies_the_incomplete_block() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let md = "<div>Intro</div>\n\n<div><video src=\"example.mp4\">Transcript</video></div>";
    let result = export_to_html_with_report(md, options(dir), &dir.join("out.html"));
    let compiled = compile_markdown_to_typst(md, Some(dir), dir, false, None);
    for warnings in [result.warnings, compiled.warnings] {
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("HTML block 2"));
    }
    for output in [result.html, compiled.body] {
        assert!(output.contains("Transcript"));
        assert!(!output.contains("<video"));
    }
}

#[test]
fn editor_marks_are_mapped_without_trusting_arbitrary_css_or_html() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let md = r##"Marks <u>UNDERLINE</u> and ==HIGHLIGHT== and <span style="color:#123456;background-color:#abc;background-image:url(BAD)" onclick="BAD">COLOR</span>.

`code ==not a highlight==`"##;
    let result = export_to_html_with_report(md, options(dir), &dir.join("out.html"));
    assert!(result.html.contains("<u>UNDERLINE</u>"));
    assert!(result.html.contains("<mark>HIGHLIGHT</mark>"));
    assert!(
        result
            .html
            .contains("<code>code ==not a highlight==</code>")
    );
    assert!(
        result
            .html
            .contains(r#"<span style="color:#123456;background-color:#aabbcc">COLOR</span>"#)
    );
    assert!(!result.html.contains("BAD"));
    let compiled = compile_markdown_to_typst(md, Some(dir), dir, false, None);
    assert!(compiled.body.contains("#underline[UNDERLINE]"));
    assert!(compiled.body.contains("#highlight[HIGHLIGHT]"));
    assert!(
        compiled
            .body
            .contains(r##"#text(fill: rgb("#123456"))[#highlight(fill: rgb("#aabbcc"))[COLOR]]"##)
    );
    assert!(!compiled.body.contains("BAD"));
}

#[test]
fn radical_indices_and_nested_roots_preserve_their_arguments() {
    assert_eq!(latex_to_typst_math(r"\sqrt{x}"), "sqrt(x)");
    assert_eq!(latex_to_typst_math(r"\sqrt[3]{x}"), "root(3,x)");
    assert_eq!(
        latex_to_typst_math(r"\sqrt [n+1]{\sqrt[3]{x}}"),
        "root(n+1,root(3,x))"
    );
    let mml = latex_to_mathml(r"\sqrt[3]{x}", false);
    assert!(mml.contains("<mroot><mrow><mi>x</mi></mrow><mrow><mn>3</mn></mrow></mroot>"));
    assert!(!mml.contains("<msqrt>"));
    let mml = latex_to_mathml(r"\sqrt [n+1]{\sqrt{x}}", true);
    assert!(mml.contains("<mroot><mrow><msqrt>"));
    assert!(mml.contains("<mi>n</mi><mo>+</mo><mn>1</mn>"));
}

#[test]
fn large_or_missing_images_are_reported_and_links_are_relative_to_the_output() {
    let tmp = tempfile::tempdir().unwrap();
    let docs = tmp.path().join("my docs");
    let out = tmp.path().join("share");
    fs::create_dir_all(&docs).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::write(docs.join("small.svg"), "<svg/>").unwrap();
    fs::File::create(docs.join("large #.svg"))
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    let md = "![photo](small.svg)\n\n<div>Visible <img src=\"large%20%23.svg#chart\" /></div>\n\n![missing](missing.png)";
    let result = export_to_html_with_report(md, options(&docs), &out.join("index.html"));
    assert!(result.html.contains("data:image/svg+xml;base64,PHN2Zy8+"));
    assert!(
        result
            .html
            .contains(r#"src="../my%20docs/large%20%23.svg#chart""#),
        "must rebase large image"
    );
    assert_eq!(result.warnings.len(), 2, "{:?}", result.warnings);
    assert!(result.warnings[0].contains("8 MiB"));
    assert!(result.warnings[1].contains("missing.png"));
    let mut linked = options(&docs);
    linked.inline_local_images = false;
    let result = export_to_html_with_report("![photo](small.svg)", linked, &out.join("index.html"));
    assert!(result.html.contains(r#"src="../my%20docs/small.svg""#));
    assert!(result.warnings.is_empty());
}

#[test]
fn standalone_templates_require_a_body_and_can_coexist_with_manifests() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("memo.typ"), "#set page(margin: 20mm)\n{{BODY}}\n").unwrap();
    fs::write(dir.join("exported.typ"), "a finished document").unwrap();
    let package = dir.join("package");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("template.json"), r#"{"id":"custom"}"#).unwrap();
    fs::write(package.join("template.typ"), "{{BODY}}").unwrap();
    let templates = list_templates(Some(dir));
    let single = templates
        .iter()
        .find(|t| !t.builtin && t.name == "memo")
        .unwrap();
    let meta = default_metadata_for_doc("", "test");
    assert!(apply_template(single, &meta, "CONTENT").contains("20mm)\nCONTENT"));
    assert!(!templates.iter().any(|t| t.name == "exported"));
    assert!(templates.iter().any(|t| t.name == "custom"));
}
