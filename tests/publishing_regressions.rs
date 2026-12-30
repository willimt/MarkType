//! Cross-format checks for content that used to change or disappear on export.
use marktype::export::{
    html::{HtmlExportOptions, export_to_html_with_report, latex_to_mathml},
    typst::{
        TypstExportRequest,
        compiler::{compile_markdown_to_typst, latex_to_typst_math},
        default_metadata_for_doc, run_typst_export, run_typst_export_localized,
        runner::{TypstAvailability, compile_typst_to_pdf, detect_typst},
        templates::{apply_template, list_templates},
    },
};
use std::{fs, path::Path};

fn options(dir: &Path) -> HtmlExportOptions<'_> {
    HtmlExportOptions {
        title: "Test",
        palette: Default::default(),
        light_print: false,
        show_toc: true,
        english: true,
        base_dir: Some(dir),
        inline_local_images: true,
        highlight_code: None,
        render_mermaid: None,
    }
}

#[test]
fn email_autolinks_are_never_relative_files_and_link_hints_are_escaped() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("share");
    fs::create_dir(&out).unwrap();
    let md = r#"<team+docs@example.org> [local](b.md 'Read "first" & check')

<p><a href="dir/" title="&quot;test&quot; &amp; preview" onclick="BAD">Folder</a></p>"#;
    let result = export_to_html_with_report(md, options(tmp.path()), &out.join("a.html"));
    assert!(result.warnings.is_empty());
    assert!(
        result
            .html
            .contains(r#"href="mailto:team+docs@example.org""#)
    );
    assert!(
        result
            .html
            .contains(r#"href="../b.md" title="Read &quot;first&quot; &amp; check""#)
    );
    assert!(
        result
            .html
            .contains(r#"href="../dir/" title="&quot;test&quot; &amp; preview""#)
    );
    assert!(!result.html.contains("BAD"));
    let typ = compile_markdown_to_typst(md, Some(tmp.path()), &out, false, None);
    assert!(
        typ.body
            .contains(r#"#link("mailto:team+docs@example.org")["#)
    );
}

#[test]
fn html_preserves_reading_semantics_without_passing_through_unknown_attributes() {
    let tmp = tempfile::tempdir().unwrap();
    let md = r#"<details open ontoggle="BAD"><summary>Keys</summary><p align="center"><kbd>Ctrl</kbd></p></details>

<table><tr><th colspan="2" style="text-align:right" onfocus="BAD">Day</th></tr>
<tr><td rowspan="2">A</td><td colspan="2 BAD">B</td></tr></table>

<ol start="12"><li>Check</li></ol>"#;
    let result = export_to_html_with_report(md, options(tmp.path()), &tmp.path().join("a.html"));
    for fragment in [
        r#"<details open><summary>Keys</summary>"#,
        r#"<p style="text-align:center"><kbd>Ctrl</kbd></p>"#,
        r#"<div class="table-wrap"><table>"#,
        r#"<th colspan="2" style="text-align:right">Day</th>"#,
        r#"<td rowspan="2">A</td><td>B</td>"#,
        r#"<ol start="12">"#,
    ] {
        assert!(result.html.contains(fragment), "missing {fragment}");
    }
    assert!(!result.html.contains("BAD"));
}

#[test]
fn readme_disclosures_keep_markdown_and_nested_sections_inside_their_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let md = r#"<details ontoggle="BAD">
<summary>文章与图片</summary>

**观察** [第 2 节](#天气)

<DETAILS open><summary>更多资料</summary>

## 天气

- 晴
- 阴

</DETAILS>

外层最后一行。

</details>

正文继续。

<details><summary>没有关闭的块</summary>

正文仍然可见。"#;
    let result = export_to_html_with_report(md, options(tmp.path()), &tmp.path().join("a.html"));
    assert!(result.warnings.is_empty());
    assert!(!result.html.contains("BAD"));
    let fragment = result.html.split_once("<main ").unwrap().1;
    let mut rest = fragment;
    for expected in [
        "<details>",
        "<summary>文章与图片</summary>",
        "<strong>观察</strong>",
        "<details open>",
        "<summary>更多资料</summary>",
        r#"<h2 id="天气">"#,
        "<li>晴</li>",
        "</details>",
        "<p>外层最后一行。</p>",
        "</details>",
        "<p>正文继续。</p>",
        "<summary>没有关闭的块</summary>",
        "</details>",
        "<p>正文仍然可见。</p>",
    ] {
        rest = rest
            .split_once(expected)
            .unwrap_or_else(|| panic!("missing {expected} in {fragment}"))
            .1;
    }
    assert_eq!(fragment.matches("</details>").count(), 3);
}

#[test]
fn moving_an_offline_page_preserves_chinese_links_without_exposing_local_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let docs = tmp.path().join("河谷 记录");
    let share = tmp.path().join("提交 目录");
    fs::create_dir_all(docs.join("图片")).unwrap();
    fs::create_dir(&share).unwrap();
    fs::write(docs.join("图片/数据 #1.svg"), "<svg/>").unwrap();
    let md = "# 观测点\n\n## 观测点\n\n[第二处](#观测点-1)\n\n![数据](图片/数据%20%231.svg)\n\n![缺图](图片/缺图.png)\n\n[另见](同事.md)";
    let report = export_to_html_with_report(md, options(&docs), &share.join("观察记录.html"));
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].contains("缺图.png"));
    assert!(!report.html.contains("缺图.png"));
    assert!(
        report
            .html
            .contains(r#"<span class="missing-image">Image unavailable · 缺图</span>"#)
    );
    assert!(report.html.contains(r##"href="#观测点-1">第二处</a>"##));
    assert!(report.html.contains("data:image/svg+xml;base64,PHN2Zy8+"));
    assert!(
        report
            .html
            .contains(r#"href="../%E6%B2%B3%E8%B0%B7%20%E8%AE%B0%E5%BD%95/同事.md""#)
    );
    assert!(!report.html.contains(&*tmp.path().to_string_lossy()));
    assert!(!report.html.contains("file:///"));
}

#[test]
fn image_notices_omit_secrets_and_failed_embeds_cannot_open_a_different_local_file() {
    let tmp = tempfile::tempdir().unwrap();
    let output = tmp.path().join("shared");
    fs::create_dir(&output).unwrap();
    fs::write(output.join("lost.png"), b"unrelated").unwrap();
    fs::write(tmp.path().join("plot.svg"), b"<svg/>").unwrap();
    let md = r#"![remote](https://person:secret@assets.example.org/private.png?key=secret#big)

![Soil & Water](lost.png?key=secret)

![figure](plot.svg?time=14:30#grid)

<p><img src="/D:/hidden/pic.png" alt="&lt;photo&gt;"><a href="\\server\hidden\doc.md">notes</a></p>"#;
    let report = export_to_html_with_report(md, options(tmp.path()), &output.join("test.html"));
    assert_eq!(report.warnings.len(), 3);
    assert!(report.warnings[0].contains("assets.example.org"));
    assert!(report.warnings[1].contains("lost.png"));
    assert!(!report.warnings.join(" ").contains("secret"));
    assert!(
        report
            .html
            .contains("data:image/svg+xml;base64,PHN2Zy8+#grid")
    );
    assert!(report.html.contains("Image unavailable · Soil &amp; Water"));
    assert!(report.html.contains("Image unavailable · &lt;photo&gt;"));
    assert!(!report.html.contains("lost.png"));
    assert!(!report.html.contains("hidden/"));
    assert!(!report.html.contains(r"\\server"));
    assert!(
        report
            .html
            .contains(r#"<meta name="referrer" content="no-referrer" />"#)
    );
    let mut linked = options(tmp.path());
    linked.inline_local_images = false;
    let report =
        export_to_html_with_report("![draft](lost.png)", linked, &output.join("test.html"));
    assert!(report.html.contains(r#"src="../lost.png""#));
    assert!(!report.html.contains(r#"src="lost.png""#));
}

#[test]
fn svg_fragment_is_preserved_when_the_image_is_embedded() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("plot.svg"), "<svg/>").unwrap();
    let result = export_to_html_with_report(
        "![slope](plot.svg?v=3#left)",
        options(tmp.path()),
        &tmp.path().join("a.html"),
    );
    assert!(
        result
            .html
            .contains(r#"src="data:image/svg+xml;base64,PHN2Zy8+#left""#)
    );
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
fn math_accents_have_native_typst_and_mathml_output() {
    for (command, function, mark) in [
        ("bar", "macron", "¯"),
        ("overline", "overline", "¯"),
        ("underline", "underline", "_"),
        ("vec", "arrow", "→"),
        ("overrightarrow", "arrow", "→"),
        ("hat", "hat", "^"),
        ("widehat", "hat", "^"),
        ("tilde", "tilde", "˜"),
        ("widetilde", "tilde", "˜"),
        ("dot", "dot", "˙"),
        ("ddot", "dot.double", "¨"),
    ] {
        let latex = format!(r"\{command}{{x}}");
        let bare = format!(r"\{command} x");
        assert_eq!(latex_to_typst_math(&latex), format!("{function}(x)"));
        assert_eq!(latex_to_typst_math(&bare), latex_to_typst_math(&latex));
        let math = latex_to_mathml(&latex, false);
        assert_eq!(latex_to_mathml(&bare, false), math);
        let start = match command {
            "underline" => r#"<munder accentunder="true" class="math-rule">"#,
            "bar" | "overline" => r#"<mover accent="true" class="math-rule">"#,
            "widehat" => r#"<mover accent="true" class="wide-hat">"#,
            "widetilde" => r#"<mover accent="true" class="wide-tilde">"#,
            _ => r#"<mover accent="true">"#,
        };
        assert!(math.contains(&format!("{start}<mrow><mi>x</mi></mrow><mo>{mark}</mo>")));
    }
}

#[test]
fn nested_math_accents_survive_inline_and_display_export() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let md = r"Mean $\bar{x}$ and velocity $\vec{\dot{v}}_i$.

$$
\hat\theta+\frac{\ddot{r}}{\sqrt{\bar{x}}}+\overline{a,b}+\widetilde{y}+\underline{z}
$$";
    let html = export_to_html_with_report(md, options(dir), &dir.join("math.html")).html;
    assert_eq!(html.matches("<mover ").count(), 8);
    assert_eq!(html.matches("<munder ").count(), 1);
    assert!(html.contains("<msub><mover "));
    assert!(html.contains("<msqrt><mrow><mover "));
    let typ = compile_markdown_to_typst(md, None, dir, false, None);
    assert!(typ.body.contains("$macron(x)$"));
    assert!(typ.body.contains("$arrow(dot(v))_i$"));
    for expr in [
        "hat(theta)",
        "frac(dot.double(r),sqrt(macron(x)))",
        r"overline(a\,b)",
        "tilde(y)",
        "underline(z)",
    ] {
        assert!(typ.body.contains(expr), "missing {expr} in {}", typ.body);
    }
    if let TypstAvailability::Found { .. } = detect_typst() {
        run_typst_export(request(md, "tech-doc", &dir.join("math.pdf"))).unwrap();
    }
}

#[test]
fn typst_fraction_is_one_atom_without_visible_grouping_parentheses() {
    for cmd in ["frac", "tfrac", "dfrac"] {
        let formula = format!(r"\{cmd}{{a+b}}{{c,d}}^2");
        assert_eq!(latex_to_typst_math(&formula), r"frac(a+b,c\,d)^2");
    }
    assert_eq!(
        latex_to_typst_math(r"\frac{1}{\frac23}"),
        "frac(1,frac(2,3))"
    );
    assert_eq!(latex_to_typst_math(r"\frac{x}{}"), r#"frac(x,"")"#);
}

#[test]
fn incomplete_and_deep_accent_arguments_preserve_readable_text() {
    assert_eq!(latex_to_typst_math(r"\bar"), r#""bar""#);
    assert_eq!(latex_to_typst_math(r"\hat{}"), r#""hat""#);
    let input = format!(r"{}x < y{}", r"\bar{".repeat(128), "}".repeat(128));
    let typ = latex_to_typst_math(&input);
    assert!(typ.contains("x < y"));
    assert_eq!(typ.matches("macron(").count(), typ.matches(')').count());
    assert!(typ.contains(r#""\\bar{"#));
    let html = latex_to_mathml(&input, false);
    assert!(html.contains("x &lt; y"));
    assert_eq!(
        html.matches("<mover ").count(),
        html.matches("</mover>").count()
    );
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
fn resizing_an_image_in_a_heading_keeps_the_title_anchor_and_image_in_both_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("图 样.svg"), DIAGRAM).unwrap();
    // The visual editor writes an HTML image when a Markdown image is resized.
    for image in [
        r#"![**地图**|120](<图 样.svg>)"#,
        r#"<img src="图%20样.svg" alt="地图" width="120" />"#,
    ] {
        let md = format!("# 记录 {image}\n\n[返回](#记录-地图)");
        let html = export_to_html_with_report(&md, options(dir), &dir.join("report.html"));
        assert!(html.warnings.is_empty());
        assert!(html.html.contains(r#"<h1 id="记录-地图">"#));
        assert!(html.html.contains(r##"<a href="#记录-地图">返回</a>"##));
        assert!(html.html.contains(r#"alt="地图" width="120""#));

        let out = dir.join("report.typ");
        let req = request(&md, "brief-report", &out);
        assert_eq!(req.metadata.title, "记录 地图");
        let typ = run_typst_export(req).unwrap().typ_source;
        assert!(typ.contains("#image("));
        assert!(typ.contains("alt: \"地图\""));
        assert!(typ.contains("#link(<mt-h-1>)[返回]"));
        assert!(!typ.contains("#metadata(\"mt-title\") <mt-h-1>"));
    }
}

const DIAGRAM: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 1"><rect width="8" height="1" fill="blue"/></svg>"#;

#[test]
fn a_linked_image_fits_the_column_and_keeps_its_requested_width_when_possible() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir(dir.join("图 片")).unwrap();
    fs::write(dir.join("图 片/样图 #1.svg"), DIAGRAM).unwrap();
    let md = r#"[![示意图|640x80](图%20片/样图%20%231.svg "原图")](https://example.org/view)"#;
    let html = export_to_html_with_report(md, options(dir), &dir.join("index.html"));
    assert!(html.warnings.is_empty());
    assert!(
        html.html
            .contains(r#"<a href="https://example.org/view"><img src="data:image/svg+xml;base64,"#)
    );
    assert!(
        html.html
            .contains(r#"alt="示意图" title="原图" width="640""#)
    );

    let typ = compile_markdown_to_typst(md, Some(dir), dir, false, None);
    assert!(typ.warnings.is_empty());
    assert!(
        typ.body
            .contains(r#"#link("https://example.org/view")[#box["#)
    );
    assert!(typ.body.contains("width: calc.min(480pt, size.width)"));
    assert!(typ.body.contains("alt: \"示意图\""));
    let TypstAvailability::Found { path, .. } = detect_typst() else {
        return;
    };
    let source = dir.join("measure.typ");
    fs::write(
        &source,
        format!(
            r#"#set page(width: 260pt, margin: 30pt)
#let linked = [{}]
#context {{
  assert.eq(measure(linked, width: 200pt).width, 200pt)
  assert.eq(measure(linked, width: 800pt).width, 480pt)
}}
#linked"#,
            typ.body.trim()
        ),
    )
    .unwrap();
    compile_typst_to_pdf(&path, &source, &dir.join("measure.pdf")).unwrap();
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

fn request<'a>(md: &'a str, template_id: &'a str, output: &'a Path) -> TypstExportRequest<'a> {
    TypstExportRequest {
        markdown: md,
        source_dir: output.parent(),
        output_pdf_path: output,
        output_typ_only: output.extension().is_some_and(|ext| ext == "typ"),
        template_id,
        custom_templates_dir: output.parent(),
        metadata: default_metadata_for_doc(md, "Report"),
        render_mermaid: None,
    }
}

#[test]
fn template_guide_examples_can_be_installed_and_exported() {
    use marktype::export::typst::templates::import_template;
    let guide = include_str!("../docs/PDF_EXPORT.md").replace("\r\n", "\n");
    let snippet = |language: &str| {
        guide
            .split_once(&format!("```{language}\n"))
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0
    };
    let tmp = tempfile::tempdir().unwrap();
    let example = tmp.path().join("memo.typ");
    let manifest = tmp.path().join("template.json");
    let library = tmp.path().join("library");
    fs::write(&example, snippet("typst")).unwrap();
    fs::write(tmp.path().join("template.typ"), snippet("typst")).unwrap();
    fs::write(&manifest, snippet("json")).unwrap();
    let ext = if matches!(detect_typst(), TypstAvailability::Found { .. }) {
        "pdf"
    } else {
        "typ"
    };
    for (index, file) in [example, manifest].into_iter().enumerate() {
        let t = import_template(&library, &file, false).unwrap();
        let dest = tmp.path().join(format!("sample-{index}.{ext}"));
        let mut req = request("# Spring\n\nWalking the valley.", &t.id, &dest);
        req.custom_templates_dir = Some(&library);
        req.metadata.show_toc = t.defaults.show_toc;
        req.metadata.show_cover = t.defaults.show_cover;
        let result = run_typst_export(req).unwrap();
        assert!(result.typ_source.contains("Walking the valley."));
        assert_eq!(result.warning_count, 0, "{:?}", result.logs);
    }
}

#[test]
fn invalidated_package_cannot_replace_output_or_fall_back_to_a_builtin() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let package = dir.join("memo");
    fs::create_dir(&package).unwrap();
    fs::write(package.join("template.json"), r#"{"id":"memo"}"#).unwrap();
    let template = package.join("template.typ");
    fs::write(&template, "Cover\n{{BODY}}").unwrap();
    let is_listed = || list_templates(Some(dir)).iter().any(|t| t.id == "memo");
    assert!(is_listed());
    let out = dir.join("previous.typ");
    fs::write(&out, "previous").unwrap();
    let req = request("Keep my text", "memo", &out);
    fs::write(&template, "Cover only").unwrap();
    assert!(!is_listed());
    assert!(run_typst_export(req).unwrap_err().contains("{{BODY}}"));
    assert_eq!(fs::read_to_string(out).unwrap(), "previous");
}

#[test]
fn all_callout_kinds_compile_in_minimal_and_styled_templates() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("memo.typ"),
        "#set page(margin: 20mm)\n#let title = \"{{DOC_TITLE}}\"\n#align(center)[#strong[#title]]\n{{BODY}}\n",
    ).unwrap();
    let package = dir.join("package");
    fs::create_dir(&package).unwrap();
    fs::write(package.join("template.json"), r#"{"id":"styled"}"#).unwrap();
    fs::write(
        package.join("template.typ"),
        "#let callout(kind: \"note\", body) = [CUSTOM #kind #body]\n{{BODY}}",
    )
    .unwrap();
    let kinds = ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"];
    let md = kinds
        .map(|kind| format!("> [!{kind}]\n> **Keep{kind}**"))
        .join("\n\n");
    let installed = matches!(detect_typst(), TypstAvailability::Found { .. });
    for (i, template) in [
        "file:memo",
        "styled",
        "tech-doc",
        "formal-spec",
        "brief-report",
    ]
    .iter()
    .enumerate()
    {
        let ext = if installed { "pdf" } else { "typ" };
        let out = dir.join(format!("callouts-{i}.{ext}"));
        let result = run_typst_export_localized(request(&md, template, &out), true).unwrap();
        let source = result.typ_source;
        assert_eq!(source.matches("#let callout(").count(), 1, "{source}");
        assert_eq!(source.contains("CUSTOM #kind"), *template == "styled");
        assert_eq!(source.contains("let labels = ("), *template == "file:memo");
        for kind in kinds {
            assert!(source.contains(&format!(r#"#callout(kind: "{}")"#, kind.to_lowercase())));
            assert!(source.contains(&format!("#strong[Keep{kind}]")));
        }
        if installed {
            assert!(fs::read(out).unwrap().starts_with(b"%PDF-"));
        }
    }
    let plain = run_typst_export(request("plain", "file:memo", &dir.join("plain.typ"))).unwrap();
    assert!(!plain.typ_source.contains("#let callout"));
}

#[test]
fn repeated_diagrams_do_not_steal_document_anchors() {
    let tmp = tempfile::tempdir().unwrap();
    let render = |_: &str| {
        Some(r#"<svg xmlns="http://www.w3.org/2000/svg"><path id="edge-0" /></svg>"#.into())
    };
    let md = "# Edge-0\n\n~~~mermaid\nflowchart TD\naccTitle: Data & \"report\"\n~~~\n\n~~~mermaid\nflowchart LR\n~~~";
    let result = export_to_html_with_report(
        md,
        HtmlExportOptions {
            render_mermaid: Some(&render),
            ..options(tmp.path())
        },
        &tmp.path().join("index.html"),
    );
    assert!(result.warnings.is_empty());
    assert_eq!(result.html.matches(r#"id="edge-0""#).count(), 1);
    assert_eq!(
        result
            .html
            .matches(r#"<img src="data:image/svg+xml;base64,"#)
            .count(),
        2
    );
    assert!(
        result
            .html
            .contains(r#"alt="Data &amp; &quot;report&quot;""#)
    );
    assert!(result.html.contains(r#"alt="Mermaid diagram 2""#));
}

#[test]
fn mermaid_fallback_identifies_diagram_and_original_line_in_both_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let md = "---\ntitle: Test\n---\n\n~~~json\n{}\n~~~\n\n~~~Mermaid\nvalid\n~~~\n\n~~~mermaid\ngraph TD; A-->B\n~~~\n\n~~~mermaid\nempty\n~~~\n".replace('\n', "\r\n");
    let render = |code: &str| {
        match code.trim() {
        "valid" => Some(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"/></svg>"#.to_owned()),
        "empty" => Some(" ".to_owned()),
        _ => None,
    }
    };
    let opts = HtmlExportOptions {
        render_mermaid: Some(&render),
        ..options(dir)
    };
    let html = export_to_html_with_report(&md, opts, &dir.join("index.html"));
    let typ = compile_markdown_to_typst(&md, Some(dir), dir, false, Some(&render));
    assert_eq!(html.warnings, typ.warnings);
    assert_eq!(html.warnings.len(), 2);
    for (warning, location) in html
        .warnings
        .iter()
        .zip(["diagram 2 (line 13)", "diagram 3 (line 17)"])
    {
        assert!(
            warning.contains(location) && warning.contains("no SVG"),
            "{warning}"
        );
    }
    assert!(html.html.contains("mermaid-card") && html.html.contains("graph TD; A--&gt;B"));
    assert!(typ.body.contains("#image(") && typ.body.contains("graph TD; A-->B"));
    let out = dir.join("diagram.typ");
    let mut req = request(&md, "tech-doc", &out);
    req.render_mermaid = Some(&render);
    let result = run_typst_export_localized(req, false).unwrap();
    assert_eq!(result.warning_count, 2);
    assert!(result.logs[0].contains("第 13 行") && result.logs[0].contains("已保留源码"));
}

#[test]
fn local_links_follow_the_document_in_markdown_and_raw_html() {
    let tmp = tempfile::tempdir().unwrap();
    let docs = tmp.path().join("my docs#1");
    let share = tmp.path().join("share");
    fs::create_dir(&docs).unwrap();
    fs::create_dir(&share).unwrap();
    fs::write(docs.join("b.md"), "# Test").unwrap();
    let md = r#"[B](b.md) [C](c%20d.md?a=b:c&x=2#Intro) [directory](assets/)
<a href="inline.md">inline</a>

<div><a href="block.html#test">block</a></div>

[fragment](#Heading) [query](?x=2) [root](/site) [remote](//example.com/x)
[web](https://example.org) [email](mailto:test@example.org) [bad](javascript:alert(1))"#;
    let html = export_to_html_with_report(md, options(&docs), &share.join("a.html")).html;
    for suffix in [
        "b.md",
        "c%20d.md?a=b:c&amp;x=2#Intro",
        "assets/",
        "inline.md",
        "block.html#test",
    ] {
        assert!(
            html.contains(&format!(r#"href="../my%20docs%231/{suffix}""#)),
            "{html}"
        );
    }
    for href in [
        "#heading",
        "?x=2",
        "/site",
        "//example.com/x",
        "https://example.org",
        "mailto:test@example.org",
        "#",
    ] {
        assert!(html.contains(&format!(r#"href="{href}""#)), "{html}");
    }
    assert!(!html.contains("javascript:"));
    let same = export_to_html_with_report(md, options(&docs), &docs.join("a.html")).html;
    assert!(same.contains(r#"href="b.md""#));
    let unavailable = share.join("missing/index.html");
    let fallback = export_to_html_with_report("[B](b.md)", options(&docs), &unavailable);
    assert!(fallback.html.contains(r#"href="b.md""#));
    assert_eq!(fallback.warnings.len(), 1);
    let external =
        export_to_html_with_report("[B](https://example.org)", options(&docs), &unavailable);
    assert!(external.warnings.is_empty());
}

#[test]
fn nested_ordered_lists_keep_their_own_counters_and_parent_marker_width() {
    let tmp = tempfile::tempdir().unwrap();
    // In Markdown, a list starting above 1 needs a blank line to interrupt
    // the preceding paragraph.
    for md in [
        "3. foo\n4. bar",
        "9. first\n\n   3. a\n   4. b\n10. second\n\n    7. c\n    8. d\n11. third",
        "0. first\n1. next\n   - bullet\n\n     5. fifth\n     6. sixth",
    ] {
        let compiled = compile_markdown_to_typst(md, None, tmp.path(), false, None);
        let nonempty = |text: &str| {
            text.lines()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(nonempty(&compiled.body), nonempty(md));
    }
}

#[test]
fn math_operators_and_display_math_keep_their_cells_in_both_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let md =
        "| Sets | Formula | Value |\n| --- | --- | --- |\n| $A \\cup B \\cap C$ | $$y$$ | 42 |";
    let html = export_to_html_with_report(md, options(dir), &dir.join("a.html")).html;
    assert!(html.contains("<mo>∪</mo>") && html.contains("<mo>∩</mo>"));
    let cells: Vec<_> = html.split("<td>").skip(1).collect();
    assert_eq!(cells.len(), 3);
    assert!(cells[1].contains("<mi>y</mi>"));
    let compiled = compile_markdown_to_typst(md, None, dir, false, None);
    assert!(compiled.body.starts_with("#table("));
    assert!(compiled.body.contains("union") && compiled.body.contains("inter"));
    assert!(
        compiled.body.contains("[$ y $],   [42],"),
        "{}",
        compiled.body
    );
    if let TypstAvailability::Found { .. } = detect_typst() {
        run_typst_export(request(md, "tech-doc", &dir.join("math.pdf"))).unwrap();
    }
}

#[test]
fn builtin_templates_use_the_selected_publishing_language() {
    let tmp = tempfile::tempdir().unwrap();
    let installed = matches!(detect_typst(), TypstAvailability::Found { .. });
    let md = "---\nauthor: Morgan\n---\n\n# Intro\n\n> [!WARNING]\n> Check\n";
    for template in list_templates(None) {
        let id = template.id.as_str();
        for english in [false, true] {
            let extension = if installed { "pdf" } else { "typ" };
            let path = tmp.path().join(format!("{id}-{english}.{extension}"));
            let result = run_typst_export_localized(request(md, id, &path), english).unwrap();
            let source = result.typ_source;
            assert!(!source.contains("{{"));
            if english {
                assert!(source.contains(r#"lang: "en""#));
                assert!(source.contains("[Table of Contents]"));
                assert!(source.contains(r#""Warning""#));
                if id == "formal-spec" {
                    assert!(source.contains(r#"author: "Author: ""#));
                    assert!(source.contains(r#"date: "Date: ""#));
                    assert!(source.contains("(mt-labels.author, doc-author)"));
                    assert!(source.contains("(mt-labels.date, doc-date)"));
                }
            } else {
                assert!(source.contains(r#"lang: "zh""#));
                assert!(source.contains("[目录]") || source.contains("[目 录]"));
            }
            if installed {
                assert!(fs::read(path).unwrap().starts_with(b"%PDF-"));
            }
        }
    }
}

#[test]
fn compact_print_layout_preserves_options_in_all_builtin_templates() {
    let tmp = tempfile::tempdir().unwrap();
    let md = r#"---
density: compact
monochrome: true
paper: A5
margin: 14mm 18mm
duplex: true
header: chapter
pageNumbers: false
lineNumbers: true
codeLanguage: false
numberFigures: true
documentId: DOC-017
---
# 测试报告

## 进展

参见[表 1](#tbl-1)。

| 参数 | 结果 |
| --- | --- |
| 预览 | 通过 |

~~~rust
fn main() {}
~~~
"#;
    let installed = matches!(detect_typst(), TypstAvailability::Found { .. });
    for tpl in list_templates(None) {
        let output = tmp.path().join(if installed {
            "layout.pdf"
        } else {
            "layout.typ"
        });
        let result = run_typst_export(request(md, &tpl.id, &output)).unwrap();
        assert_eq!(result.warning_count, 0, "{:?}", result.logs);
        let source = &result.typ_source;
        for setting in [
            "mt-compact = true",
            "mt-duplex = true",
            "mt-mono = true",
            "mt-print = true",
            "mt-line-numbers = true",
            "mt-code-language = false",
            "mt-page-numbers = false",
            "mt-number-figures = true",
            "mt-chapter-break = false",
            "show-cover = false",
            "show-toc = false",
            r#"mt-paper = "a5""#,
            r#"mt-header = "chapter""#,
            r#"mt-document-id = "DOC-017""#,
        ] {
            assert!(source.contains(setting), "{} missing {setting}", tpl.id);
        }
        assert!(!source.contains("\n= 测试报告"));
        assert!(source.contains("\n= 进展"));
        assert!(!source.contains("{{"));
    }
}

#[test]
fn typst_warning_count_includes_diagnostics_but_not_their_context_lines() {
    if !matches!(detect_typst(), TypstAvailability::Found { .. }) {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(
        dir.join("warn.typ"),
        "#set text(font: \"MarkTypeNonexistentFontForWarningTest\")\n{{BODY}}",
    )
    .unwrap();
    let result = run_typst_export(request(
        "![x](missing.png)",
        "file:warn",
        &dir.join("warn.pdf"),
    ))
    .unwrap();
    assert_eq!(result.warning_count, 2, "{:?}", result.logs);
    assert!(result.logs[0].contains("missing.png"));
    assert!(result.logs[1].starts_with("warning:"));
}
