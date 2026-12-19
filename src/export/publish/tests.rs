use super::*;
use std::{fs::File, io::Read};
use tempfile::tempdir;

const A:&[u8]=br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="blue"/></svg>"#;
const B:&[u8]=br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="red"/></svg>"#;

fn doc(dir: &Path, src: &str) -> Document {
    Document {
        title: "草稿".into(),
        base: Some(dir.to_owned()),
        source: Some(src.into()),
        ..Default::default()
    }
}

#[test]
fn repeated_reference_targets_have_a_separate_byte_budget() {
    let mut bytes = storage::MAX_DOC_BYTES - 4;
    scan::count_urls(&mut bytes, 4, true).unwrap();
    assert!(scan::count_urls(&mut bytes, 1, true).is_err());
    assert!(scan::count_urls(&mut bytes, usize::MAX, false).is_err());
}

fn read_zip(path: &Path) -> (String, Vec<(String, Vec<u8>)>) {
    let mut zip = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut md = String::new();
    let mut files = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        assert!(f.enclosed_name().is_some());
        if f.name().ends_with(".md") && !f.name().contains('/') {
            assert!(md.is_empty());
            f.read_to_string(&mut md).unwrap();
        } else {
            let name = f.name().to_owned();
            assert!(name.starts_with("assets/") && name.is_ascii());
            let mut bytes = Vec::new();
            f.read_to_end(&mut bytes).unwrap();
            files.push((name, bytes));
        }
    }
    (md, files)
}

#[test]
fn zip_round_trip_rewrites_only_destinations_and_preserves_unicode_titles_and_code() {
    let root = tempdir().unwrap();
    let path = root.path().join("草稿.zip");
    fs::write(root.path().join("图 (一)#.svg"), A).unwrap();
    fs::write(root.path().join("别名.svg"), A).unwrap();
    let md = concat!(
        "\u{feff}---\r\ntitle: 记录\r\n---\r\n",
        "[![图注|640](<图 (一)%23.svg> \"说明\")](图%20(一)%23.svg)\r\n\r\n",
        "![别名][图]\r\n\r\n[图]: 别名.svg '原始标题'\r\n\r\n",
        "<p><img alt='测试' src=\"别名.svg\" width=\"180\" align=\"right\"></p>\r\n\r\n",
        "~~~markdown\r\n![原样](别名.svg)\r\n~~~\r\n",
        "<!-- <img src='别名.svg'> -->\r\n"
    );
    let report = bundle(doc(root.path(), md), &path, false, false, &|| false).unwrap();
    assert_eq!(report.images, 1);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let (out, files) = read_zip(&path);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].1, A);
    let name = &files[0].0;
    assert!(out.starts_with("\u{feff}---\r\ntitle: 记录\r\n---\r\n"));
    assert!(
        out.contains(&format!("[![图注|640](<{name}> \"说明\")]({name})")),
        "{out}"
    );
    assert!(out.contains(&format!("[图]: {name} '原始标题'")), "{out}");
    assert!(
        out.contains(&format!("src=\"{name}\" width=\"180\" align=\"right\"")),
        "{out}"
    );
    assert!(
        out.ends_with(
            "~~~markdown\r\n![原样](别名.svg)\r\n~~~\r\n<!-- <img src='别名.svg'> -->\r\n"
        )
    );
    assert_eq!(fs::read(root.path().join("别名.svg")).unwrap(), A);
}

#[test]
fn zip_keeps_remote_urls_offline_and_never_packages_parent_paths_or_unrecognized_files() {
    let root = tempdir().unwrap();
    let dir = root.path().join("章");
    fs::create_dir(&dir).unwrap();
    fs::write(root.path().join("sensitive.svg"), A).unwrap();
    fs::write(dir.join("fake.png"), "private text").unwrap();
    let md = "![1](../sensitive.svg) ![2](%2E%2E%2Fsensitive.svg) ![3](fake.png)\n\n![4](https://example.org/remote.svg?token=secret)";
    let path = dir.join("safe.zip");
    let report = bundle(doc(&dir, md), &path, false, true, &|| false).unwrap();
    assert_eq!(report.images, 0);
    assert_eq!(report.warnings.len(), 4);
    assert!(!report.warnings.join(" ").contains("secret"));
    let (out, files) = read_zip(&path);
    assert_eq!(md, out);
    assert!(files.is_empty());
}

#[test]
fn zip_uses_exact_recovery_asset_if_a_draft_has_a_conflicting_filename() {
    let root = tempdir().unwrap();
    let draft = tempdir().unwrap();
    fs::write(root.path().join("same.svg"), A).unwrap();
    fs::write(draft.path().join("same.svg"), B).unwrap();
    let mut d = doc(root.path(), "![x](same.svg)");
    d.draft_dir = Some(draft.path().into());
    d.draft_assets.insert("same.svg".into());
    let dest = root.path().join("draft.zip");
    bundle(d, &dest, false, true, &|| false).unwrap();
    let (_, files) = read_zip(&dest);
    assert_eq!(files[0].1, B);
}

#[test]
fn cancel_and_invalid_extension_leave_existing_destinations_untouched() {
    let root = tempdir().unwrap();
    for name in ["original.md", "existing.zip"] {
        let dest = root.path().join(name);
        fs::write(&dest, "before").unwrap();
        assert!(
            bundle(doc(root.path(), "# updated"), &dest, false, true, &|| name
                == "existing.zip")
            .is_err()
        );
        assert_eq!(fs::read_to_string(dest).unwrap(), "before");
    }
}

#[test]
fn merge_honors_selected_order_and_live_text_and_isolates_reference_definitions() {
    let root = tempdir().unwrap();
    let mut chapters = Vec::new();
    for (name, bytes) in [("乙", B), ("甲", A)] {
        let dir = root.path().join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("image.svg"), bytes).unwrap();
        let path = dir.join("稿.md");
        let body = format!(
            "---\ntitle: ignored\n---\n# 标题\n\n{name} [本章](#标题)\n\n![图][cover]\n\n[cover]: image.svg \"图\"\n\n注[^1]\n\n[^1]: {name}的注释\n"
        );
        let source = if name == "乙" {
            fs::write(&path, "# stale text").unwrap();
            Some(format!("{body}\n\n[下篇](../甲/稿.md#标题)\n"))
        } else {
            fs::write(&path, body).unwrap();
            None
        };
        chapters.push(Document {
            title: name.into(),
            path: Some(path),
            base: Some(dir),
            source,
            ..Default::default()
        });
    }
    let merged = merge(chapters, false, true, &|| false).unwrap();
    assert!(merged.warnings.is_empty(), "{:?}", merged.warnings);
    let result = &merged.source;
    assert!(!result.contains("ignored") && !result.contains("stale text"));
    assert!(result.find("乙 [本章]").unwrap() < result.find("甲 [本章]").unwrap());
    assert!(result.contains("甲 [本章](#标题-1)"), "{result}");
    assert!(result.contains("[下篇](#标题-1)"), "{result}");
    for n in [1, 2] {
        assert!(result.contains(&format!("![图][mt{n}-cover]")), "{result}");
        assert!(
            result.contains(&format!("[mt{n}-cover]: assets/")),
            "{result}"
        );
        assert!(result.contains(&format!("[^mt{n}-1]:")), "{result}");
    }
    let images = fs::read_dir(merged.directory.path().join("assets"))
        .unwrap()
        .count();
    assert_eq!(images, 2);
    let out = root.path().join("export");
    fs::create_dir(&out).unwrap();
    let compiled = crate::export::typst::compiler::compile_markdown_to_typst(
        result,
        Some(merged.directory.path()),
        &out,
        false,
        None,
    );
    assert_eq!(
        fs::read_dir(&out).unwrap().count(),
        2,
        "{:?}",
        compiled.warnings
    );
    let staged = merged.directory.path().to_owned();
    drop(merged);
    assert!(!staged.exists());
    assert_eq!(
        fs::read_to_string(root.path().join("乙/稿.md")).unwrap(),
        "# stale text"
    );
}

#[test]
fn selected_root_allows_shared_sibling_images_but_traversal_remains_confined() {
    let root = tempdir().unwrap();
    let dir = root.path().join("folder");
    fs::create_dir(&dir).unwrap();
    fs::write(root.path().join("shared.svg"), A).unwrap();
    let mut d = doc(&dir, "![图](../shared.svg)");
    assert!(d.local_path("../shared.svg", true).is_none());
    d.folder = Some(root.path().to_owned());
    assert!(d.local_path("../shared.svg", true).is_some());
    for bad in [
        "../../secret.png",
        "%2F%2Fserver/share",
        "C:%5Csecret.png",
        "file:///tmp/secret.png",
        "../shared.svg:stream",
        "CON.svg",
    ] {
        assert!(d.local_path(bad, true).is_none(), "{bad}");
    }
    let merged = merge(
        vec![d, doc(root.path(), "## 文稿二")],
        false,
        false,
        &|| false,
    )
    .unwrap();
    assert!(merged.warnings.is_empty());
    assert!(merged.source.contains("![图](assets/"));
    assert!(merged.source.contains("# 草稿\n\n## 文稿二"));
}

#[cfg(unix)]
#[test]
fn symlinks_to_private_assets_are_never_bundled() {
    let root = tempdir().unwrap();
    let private = tempdir().unwrap();
    fs::write(private.path().join("image.svg"), A).unwrap();
    std::os::unix::fs::symlink(private.path(), root.path().join("alias")).unwrap();
    let input = doc(root.path(), "![x](alias/image.svg)");
    assert!(input.local_path("alias/image.svg", true).is_none());
}

#[test]
fn checks_skip_code_and_frontmatter_keep_crlf_offsets_and_detect_local_issues() {
    let root = tempdir().unwrap();
    fs::write(root.path().join("另 一篇.md"), "# 概要\n\n## 数据图").unwrap();
    let md = concat!(
        "---\r\ntitle: Test\r\n---\r\n# 标题\r\n\r\n",
        "### 跳级\r\n\r\n![丢失](bad.svg)\r\n\r\n",
        "[坏链接](no.md) [正常](另%20一篇.md#数据图) [坏锚点](#缺失)\r\n\r\n",
        "$\\frac{1}$ \r\n\r\n[联网](https://example.org/a)\r\n\r\n",
        "~~~markdown\r\n### 跳级\r\n![代码](bad.svg)\r\n~~~\r\n"
    );
    let report = preflight(doc(root.path(), md), false, false, &|| false).unwrap();
    assert_eq!(report.remote, 1);
    assert_eq!(report.images, 1);
    assert_eq!(report.formulas, 1);
    assert!(report.issues[0].target.is_none());
    assert_eq!(&md[report.issues[1].target.clone().unwrap()], "bad.svg");
    assert_eq!(&md[report.issues[2].target.clone().unwrap()], "no.md");
    let actual = report
        .issues
        .iter()
        .map(|issue| (issue.line, issue.start))
        .collect::<Vec<_>>();
    let expected = [
        (6, "### 跳级"),
        (8, "![丢失]"),
        (10, "[坏链接]"),
        (10, "[坏锚点]"),
        (12, "$\\frac"),
    ]
    .map(|(line, key)| (line, md.find(key).unwrap()));
    assert_eq!(
        actual,
        expected,
        "{:?}",
        report.issues.iter().map(|i| &i.message).collect::<Vec<_>>()
    );
}

#[test]
fn checks_duplicate_anchors_labels_and_html_attributes() {
    let root = tempdir().unwrap();
    let md = "# 重复\n\n## 重复\n\n[重复](#重复-1) [缺失][absent]\n\n<p><a href='missing.md'>link</a><img alt='src=\"ignored\"' src='bad.svg'></p>";
    let r = preflight(doc(root.path(), md), false, true, &|| false).unwrap();
    assert_eq!(r.headings, 2);
    assert_eq!(r.images, 1);
    assert_eq!(
        r.issues.len(),
        3,
        "{:?}",
        r.issues.iter().map(|i| &i.message).collect::<Vec<_>>()
    );
    assert!(r.issues.iter().any(|i| i.message.contains("definition")));
}

#[test]
fn merge_compiles_a_real_pdf_with_chapter_images_and_links_when_typst_is_installed() {
    use crate::export::typst::{
        TypstExportRequest, default_metadata_for_doc, run_selected_export,
        runner::{TypstAvailability, detect_typst},
    };
    if !matches!(detect_typst(), TypstAvailability::Found { .. }) {
        return;
    }
    let root = tempdir().unwrap();
    let mut docs = Vec::new();
    for (folder, bytes) in [("第一篇", A), ("第二篇", B)] {
        let dir = root.path().join(folder);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("相同 名称.svg"), bytes).unwrap();
        let md = format!(
            "---\ntitle: hidden\n---\n# {folder}\n\n## 数据\n\n![测试图|320](<相同 名称.svg>)\n\n[数据](#数据) · $x^2$\n"
        );
        docs.push(doc(&dir, &md));
    }
    let merged = merge(docs, false, false, &|| false).unwrap();
    assert!(merged.warnings.is_empty(), "{:?}", merged.warnings);
    assert!(merged.source.contains("[数据](#数据-1)"));
    let dest = root.path().join("合并验证.pdf");
    let mut metadata = default_metadata_for_doc("", "合并验证");
    metadata.show_cover = true;
    metadata.show_toc = true;
    run_selected_export(
        TypstExportRequest {
            markdown: &merged.source,
            source_dir: Some(merged.directory.path()),
            output_pdf_path: &dest,
            output_typ_only: false,
            template_id: "tech-doc",
            custom_templates_dir: None,
            metadata,
            render_mermaid: None,
        },
        false,
        None,
    )
    .unwrap();
    let pdf = fs::read(dest).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.trim_ascii_end().ends_with(b"%%EOF"));
}

#[test]
fn incomplete_markup_cannot_hide_the_next_chapter() {
    let root = tempdir().unwrap();
    for broken in ["# Intro\n\n~~~rust\ncode", "# Intro\n\n<!-- broken"] {
        let docs = vec![
            doc(root.path(), broken),
            doc(root.path(), "# Second\n\ncontent"),
        ];
        assert!(merge(docs, false, true, &|| false).is_err());
    }
}

#[test]
fn display_math_checks_distinguish_unterminated_math_from_currency_and_code() {
    let root = tempdir().unwrap();
    let md = "# Math\n\nUSD $20, \\$\\$\n\n~~~tex\n$$\n~~~\n\n$$\nx^2\n";
    let r = preflight(doc(root.path(), md), false, true, &|| false).unwrap();
    assert_eq!(r.issues.len(), 1);
    assert_eq!(r.issues[0].line, 9);
}

#[test]
fn zip_handles_multiline_html_and_duplicate_basenames() {
    let root = tempdir().unwrap();
    for (folder, bytes) in [("a", A), ("b", B)] {
        let dir = root.path().join(folder);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("file.svg"), bytes).unwrap();
    }
    let md = "<div>\n<img\n  alt='one'\n  src='a/file.svg'\n  width='128'>\n<img src=b/file.svg>\n</div>\n";
    let path = root.path().join("images.zip");
    let report = bundle(doc(root.path(), md), &path, false, true, &|| false).unwrap();
    assert_eq!(report.images, 2);
    let (out, files) = read_zip(&path);
    for (file, data) in files {
        let expected = if data == A {
            format!("src='{file}'")
        } else {
            format!("src={file}>")
        };
        assert!(out.contains(&expected), "{out}");
    }
    assert!(out.contains("width='128'"));
}

#[test]
fn workspace_folder_allows_sibling_assets_blocks_escape_and_uses_readable_bundle_names() {
    let root = tempdir().unwrap();
    let docs_dir = root.path().join("notes");
    let assets_dir = root.path().join("assets");
    fs::create_dir(&docs_dir).unwrap();
    fs::create_dir(&assets_dir).unwrap();
    fs::write(assets_dir.join("pic.svg"), A).unwrap();
    fs::write(root.path().parent().unwrap().join("escape.svg"), B).unwrap();

    let make_ok_doc = || {
        let mut d = doc(
            &docs_dir,
            "# Chapter One\n\n![Diagram](../assets/pic.svg)\n",
        );
        d.path = Some(docs_dir.join("Chapter One!.md"));
        d.folder = Some(root.path().to_owned());
        d
    };

    let report = preflight(make_ok_doc(), false, true, &|| false).unwrap();
    assert!(
        report.issues.is_empty(),
        "{:?}",
        report.issues.iter().map(|i| &i.message).collect::<Vec<_>>()
    );

    let zip_path = root.path().join("out.zip");
    let bundled = bundle(make_ok_doc(), &zip_path, false, true, &|| false).unwrap();
    assert_eq!(bundled.images, 1);

    let archive = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
    let names = (0..archive.len())
        .map(|i| archive.name_for_index(i).unwrap().to_owned())
        .collect::<Vec<_>>();
    assert!(names.iter().any(|n| n == "chapter-one.md"), "{names:?}");
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("assets/pic-") && n.ends_with(".svg")),
        "{names:?}"
    );
    let (md, files) = read_zip(&zip_path);
    assert_eq!(files.len(), 1);
    assert!(md.contains(&files[0].0), "{md}");

    let mut bad_doc = doc(&docs_dir, "![Bad](../../escape.svg)\n");
    bad_doc.path = Some(docs_dir.join("con.md"));
    bad_doc.folder = Some(root.path().to_owned());
    assert_eq!(bundle_markdown_name(bad_doc.path.as_deref()), "document.md");
    let bad_report = preflight(bad_doc, false, true, &|| false).unwrap();
    assert_eq!(bad_report.issues.len(), 1);
}
