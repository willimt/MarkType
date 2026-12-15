use super::*;
use crate::export::typst::{
    TypstExportRequest, default_metadata_for_doc, run_typst_export,
    runner::{TypstAvailability, detect_typst},
};
use tempfile::tempdir;

fn package(root: &Path, name: &str, json: &str, body: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    let manifest = dir.join(MANIFEST);
    fs::write(&manifest, json).unwrap();
    fs::write(dir.join(ENTRY), body).unwrap();
    manifest
}

#[test]
fn copies_keep_user_colors_labels_defaults_and_independent_files() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("templates");
    let mut base = builtin_templates().remove(0);
    base.entry_source = base.entry_source.replace("#C85A32", "#245799");
    assert!(base.entry_source.contains("#245799"));
    let name = "设计 · 讨论 / α";
    let first = create_template_copy(&root, &base, name, false).unwrap();
    assert_eq!(first.name, name);
    assert_eq!(first.base_template, base.id);
    assert!(!first.builtin);
    assert_eq!(first.defaults, base.defaults);
    assert_eq!(first.labels, base.labels);
    assert_eq!(first.labels_en, base.labels_en);
    assert!(first.entry_source.contains("#245799"));
    assert_eq!(first.entry_source.matches("{{BODY}}").count(), 1);
    let entry = first.source_path.as_ref().unwrap();
    assert!(entry.is_absolute() && entry.starts_with(&root));
    assert_eq!(entry.parent().unwrap().parent(), Some(root.as_path()));
    let second = create_template_copy(&root, &base, name, true).unwrap();
    assert_ne!(first.id, second.id);
    assert_ne!(first.source_path, second.source_path);
    assert_ne!(first.name, second.name);
    let (all, issues) = scan_templates(Some(&root), false);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(all.contains(&first) && all.contains(&second));
    fs::write(entry, "#set page(margin: 1cm)\n{{BODY}}").unwrap();
    let (changed, issues) = scan_templates(Some(&root), true);
    assert!(issues.is_empty(), "{issues:?}");
    assert!(!changed.contains(&first));
    assert!(changed.contains(&second));
}

#[test]
fn copy_names_cannot_escape_the_library_or_replace_a_preexisting_directory() {
    let dir = tempdir().unwrap();
    let base = builtin_templates().remove(0);
    let occupied = dir.path().join("custom-aux");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("keep.txt"), "old").unwrap();
    assert!(create_template_copy(dir.path(), &base, "   ", false).is_err());
    let copy = create_template_copy(dir.path(), &base, "../../AUX", true).unwrap();
    assert_eq!(copy.id, "custom-aux-2");
    assert_eq!(
        copy.source_path.unwrap().parent().unwrap().parent(),
        Some(dir.path())
    );
    assert_eq!(
        fs::read_to_string(occupied.join("keep.txt")).unwrap(),
        "old"
    );
    assert!(!occupied.join(MANIFEST).exists());
}

#[test]
fn valid_standalone_imports_accept_utf8_bom_and_never_overwrite_files() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    let path = dir.path().join("简报.TYP");
    fs::write(&path, "\u{feff}#set page(margin: 18mm)\n{{BODY}}").unwrap();
    let added = import_template(&root, &path, false).unwrap();
    assert_eq!(added.id, "file:简报");
    assert!(added.entry_source.starts_with("#set"));
    let copy = added.source_path.as_ref().unwrap();
    assert_eq!(copy, &root.join("简报.TYP"));
    fs::write(&path, "changed\n{{BODY}}").unwrap();
    assert!(
        import_template(&root, &path, true)
            .unwrap_err()
            .contains("already exists")
    );
    assert!(scan_templates(Some(&root), true).0.contains(&added));

    // Even an invalid destination file (not found in the catalog) belongs to the user.
    fs::write(copy, "not a template").unwrap();
    assert!(import_template(&root, &path, false).is_err());
    assert_eq!(fs::read_to_string(copy).unwrap(), "not a template");
}

#[test]
fn package_import_normalizes_entry_but_preserves_extension_metadata() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    let source = dir.path().join("external");
    fs::create_dir_all(source.join("nested")).unwrap();
    let manifest = source.join(MANIFEST);
    fs::write(
        &manifest,
        r#"{
        "id": "../foreign",
        "baseTemplate": "brief-report",
        "name": "示例",
        "nameEn": "Example",
        "entry": "nested/start.typ",
        "extension": {"note": 7},
        "defaults": {"showCover": true}
    }"#,
    )
    .unwrap();
    fs::write(source.join("nested/start.typ"), "{{BODY}}").unwrap();
    fs::write(source.join("private.txt"), "do not copy").unwrap();
    let added = import_template(&root, &manifest, true).unwrap();
    assert_eq!(added.id, "../foreign");
    assert_eq!(added.display_name(true), "Example");
    assert_eq!(added.base_template, "brief-report");
    assert!(added.defaults.show_cover);
    let entry = added.source_path.as_ref().unwrap();
    assert!(entry.starts_with(&root));
    assert_eq!(entry.file_name().unwrap(), ENTRY);
    let installed = entry.parent().unwrap();
    assert_eq!(fs::read_dir(installed).unwrap().count(), 2);
    let raw: Value = serde_json::from_slice(&fs::read(installed.join(MANIFEST)).unwrap()).unwrap();
    assert_eq!(raw["extension"]["note"], 7);
    assert_eq!(raw["entry"], ENTRY);
    assert!(
        fs::read_to_string(&manifest)
            .unwrap()
            .contains("nested/start.typ")
    );
    assert!(scan_templates(Some(&root), true).0.contains(&added));
    assert!(import_template(&root, &manifest, true).is_err());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
}

#[test]
fn reject_invalid_imports_before_creating_the_library() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    let plain = dir.path().join("entry.typ");
    for invalid in ["missing", "// {{BODY}}", "   // {{BODY}}\ncover"] {
        fs::write(&plain, invalid).unwrap();
        let error = import_template(&root, &plain, false).unwrap_err();
        assert!(error.contains("{{BODY}}"));
    }
    fs::write(&plain, [0xff]).unwrap();
    assert!(
        import_template(&root, &plain, true)
            .unwrap_err()
            .contains("UTF-8")
    );
    fs::write(&plain, "{{BODY}}").unwrap();
    for json in [
        r#"["as-array"]"#,
        r#"{"id":"first","id":"second"}"#,
        r#"{"id":"tech-doc"}"#,
        r#"{"id":"  "}"#,
        r#"{"id":"bad","entry":"../entry.typ"}"#,
        r#"{"id":"bad","entry":"not-found.typ"}"#,
        r#"{"id":"bad","entry":"template.json","note":"{{BODY}}"}"#,
        r#"{"id":"bad","entry":"C:/entry.typ"}"#,
    ] {
        let source = package(dir.path(), "reject", json, "{{BODY}}");
        assert!(import_template(&root, &source, false).is_err(), "{json}");
    }
    assert!(!root.exists());
}

#[test]
fn validate_and_insert_the_same_live_body_slot() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    let source = dir.path().join("slots.typ");
    for invalid in [
        "#set page(\"a4\") // {{BODY}}",
        "/* outside /* inside */ {{BODY}} */",
        "#let example = \"a \\\"quote\\\" {{BODY}}\"",
        "`{{BODY}}`",
        "```typ\n{{BODY}}\n```",
        "\\{{BODY}}",
        "{{BODY}}\n// reminder\n{{BODY}}",
    ] {
        fs::write(&source, invalid).unwrap();
        let err = import_template(&root, &source, true).unwrap_err();
        assert!(err.contains("{{BODY}}"), "{invalid}: {err}");
        assert!(!root.exists());
    }
    let valid = r#"// {{BODY}} is shown in the example
#let title = "{{DOC_TITLE}}"
#let example = "https://example.org/\"{{BODY}}\""
/* /* nested */ {{BODY}} */ #let n = 2 // {{BODY}}
`{{BODY}}`
#block[{{BODY}}]"#;
    fs::write(&source, valid).unwrap();
    let installed = import_template(&root, &source, true).unwrap();
    let meta = default_metadata_for_doc("", "标题");
    let rendered = crate::export::typst::templates::apply_template(
        &installed,
        &meta,
        "first paragraph\n\nlast paragraph",
    );
    let expected = valid.replace("{{DOC_TITLE}}", "标题").replace(
        "#block[{{BODY}}]",
        "#block[first paragraph\n\nlast paragraph]",
    );
    assert_eq!(rendered, expected);
}

#[test]
fn shortened_copy_keeps_the_heading_and_compiles_plain_tables() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    let base = builtin_templates().remove(1);
    assert_eq!(base.id, "formal-spec");
    let copy = create_template_copy(&root, &base, "Shortened", true).unwrap();
    let md = "# Overview\n\n| Name | Value |\n| --- | --- |\n| A | 1 |";
    let meta = default_metadata_for_doc(md, "Test");
    assert!(copy.displays_title(&meta));
    assert!(copy.supports_numbered_tables());
    let has_typst = matches!(detect_typst(), TypstAvailability::Found { .. });
    let dest = dir
        .path()
        .join(if has_typst { "test.pdf" } else { "test.typ" });
    for source in [
        "#set page(margin: 1cm)\n{{BODY}}",
        "#let doc-title = \"{{DOC_TITLE}}\"\n// mt-balanced-title(doc-title)\n/* #let mt-table-head-style = (:) */\n{{BODY}}",
    ] {
        fs::write(copy.source_path.as_ref().unwrap(), source).unwrap();
        let result = run_typst_export(TypstExportRequest {
            markdown: md,
            source_dir: None,
            output_pdf_path: &dest,
            output_typ_only: !has_typst,
            template_id: &copy.id,
            custom_templates_dir: Some(&root),
            metadata: meta.clone(),
            render_mermaid: None,
        })
        .unwrap();
        assert_eq!(result.warning_count, 0);
        assert!(result.typ_source.contains("= Overview\n"));
        assert!(result.typ_source.contains("#table("));
        assert!(!result.typ_source.contains("#mt-numbered-table("));
    }
}

#[test]
fn scan_surfaces_localized_problems_and_stably_resolves_duplicate_ids() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    package(root, "z", r#"{"id":"dup"}"#, "last {{BODY}}");
    package(root, "a", r#"{"id":"dup"}"#, "first {{BODY}}");
    package(root, "b", "{bad", "{{BODY}}");
    package(root, "c", r#"{"id":"tech-doc"}"#, "{{BODY}}");
    package(root, "d", r#"{"id":"empty"}"#, "no body");
    package(
        root,
        "e",
        r#"{"id":"missing","entry":"other.typ"}"#,
        "{{BODY}}",
    );
    package(root, "f", r#"{"id":"unique","name":"dup"}"#, "{{BODY}}");
    let (en, issues) = scan_templates(Some(root), true);
    let (zh, problems) = scan_templates(Some(root), false);
    assert_eq!(en, zh);
    let custom: Vec<_> = en.iter().filter(|t| !t.builtin).collect();
    assert_eq!(custom.len(), 2);
    assert_eq!(custom[0].entry_source, "first {{BODY}}");
    assert_eq!(custom[1].id, "unique");
    for text in [
        "Duplicate template ID",
        "Duplicate display name",
        "{{BODY}}",
        "Invalid template.json",
        "other.typ",
    ] {
        assert!(issues.iter().any(|s| s.contains(text)), "{issues:?}");
    }
    for text in [
        "重复的模板 ID",
        "模板名称重复",
        "正文占位符",
        "无法解析",
        "找不到",
    ] {
        assert!(problems.iter().any(|s| s.contains(text)), "{problems:?}");
    }
}

#[cfg(any(unix, windows))]
#[test]
fn linked_entries_cannot_load_files_outside_the_package() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    let source = package(
        &root,
        "bad-link",
        r#"{"id":"bad","entry":"link.typ"}"#,
        "{{BODY}}",
    );
    let secret = dir.path().join("private.typ");
    let alias = source.parent().unwrap().join("link.typ");
    fs::write(&secret, "outside {{BODY}}").unwrap();
    #[cfg(windows)]
    if let Err(err) = std::os::windows::fs::symlink_file(&secret, &alias) {
        if err.raw_os_error() == Some(1314) {
            return; // Windows may require special privileges to create symlinks.
        }
        panic!("{err}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret, &alias).unwrap();
    let (list, problems) = scan_templates(Some(&root), true);
    assert!(list.iter().all(|tpl| tpl.id != "bad"));
    assert!(problems.iter().any(|s| s.contains("links")));
    assert!(import_template(&root, &source, true).is_err());
    assert!(import_template(&root, &alias, true).is_err());
}

#[test]
fn standalone_and_package_defaults_are_ready_for_both_preview_and_export() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("single.typ"), "{{BODY}}").unwrap();
    package(root, "unspecified", r#"{"id":"unspecified"}"#, "{{BODY}}");
    package(
        root,
        "zero",
        r#"{"id":"zero","defaults":{"tocDepth":0}}"#,
        "{{BODY}}",
    );
    package(
        root,
        "four",
        r#"{"id":"four","defaults":{"tocDepth":4}}"#,
        "{{BODY}}",
    );
    let (templates, issues) = scan_templates(Some(root), true);
    assert!(issues.is_empty(), "{issues:?}");
    let defaults = |id: &str| &templates.iter().find(|t| t.id == id).unwrap().defaults;
    let single = defaults("file:single");
    assert!(single.show_cover && single.show_toc && single.shift_headings);
    assert_eq!(single.toc_depth, 2);
    assert_eq!(defaults("unspecified").toc_depth, 2);
    assert_eq!(defaults("zero").toc_depth, 2);
    assert_eq!(defaults("four").toc_depth, 4);
    assert!(!defaults("unspecified").show_cover);
}

#[test]
fn existing_templates_win_over_package_aliases_and_duplicate_imports() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    package(&root, "a", r#"{"id":"file:z"}"#, "shadow {{BODY}}");
    fs::write(root.join("z.typ"), "standalone {{BODY}}").unwrap();
    package(
        &root,
        "z-existing",
        r#"{"id":"report"}"#,
        "existing {{BODY}}",
    );
    let source = package(
        dir.path(),
        "incoming",
        r#"{"id":"report"}"#,
        "incoming {{BODY}}",
    );
    assert!(
        import_template(&root, &source, true)
            .unwrap_err()
            .contains("already exists")
    );
    let (list, issues) = scan_templates(Some(&root), true);
    let get = |id: &str| &list.iter().find(|t| t.id == id).unwrap().entry_source;
    assert_eq!(get("file:z"), "standalone {{BODY}}");
    assert_eq!(get("report"), "existing {{BODY}}");
    assert!(
        issues
            .iter()
            .any(|line| line.contains("Duplicate template ID file:z"))
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
}

#[test]
fn temporary_entry_errors_reserve_ids_for_repairs_without_masking_valid_peers() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    package(
        &root,
        "a",
        r#"{"id":"custom-annual","entry":"missing.typ"}"#,
        "{{BODY}}",
    );
    let incoming = package(
        dir.path(),
        "incoming",
        r#"{"id":"custom-annual"}"#,
        "import {{BODY}}",
    );
    assert!(
        import_template(&root, &incoming, false)
            .unwrap_err()
            .contains("模板 ID 已存在")
    );
    let copy = create_template_copy(&root, &builtin_templates()[0], "Annual", true).unwrap();
    assert_eq!(copy.id, "custom-annual-2");
    package(&root, "b", r#"{"id":"custom-annual"}"#, "valid {{BODY}}");
    let (list, issues) = scan_templates(Some(&root), true);
    assert_eq!(issues.len(), 1);
    assert!(issues[0].contains("missing.typ"));
    assert!(
        list.iter()
            .any(|t| t.id == "custom-annual" && t.entry_source == "valid {{BODY}}")
    );
}

#[test]
fn a_duplicate_package_cannot_exhaust_the_budget_with_its_entry() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let dup = r#"{"id":"tech-doc"}"#;
    let other = r#"{"id":"other"}"#;
    package(root, "a", dup, &"x".repeat(1024));
    package(root, "b", other, "{{BODY}}");
    let mut budget = ScanBudget {
        bytes: (dup.len() + other.len() + "{{BODY}}".len()) as u64,
        ..Default::default()
    };
    let (list, issues) = scan_library(Some(root), TemplateIo { english: true }, &mut budget);
    assert!(!budget.truncated);
    assert_eq!(budget.bytes, 0);
    assert!(list.iter().any(|t| t.id == "other"));
    assert_eq!(issues.len(), 1);
    assert!(issues[0].contains("Duplicate template ID tech-doc"));
}

#[test]
fn scan_charges_invalid_utf8_and_manifests_against_the_total_byte_budget() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let json = r#"{"id":"pkg"}"#;
    package(root, "c", json, "{{BODY}}");
    fs::write(root.join("b.typ"), "{{BODY}}").unwrap();
    fs::write(root.join("a.typ"), [0xff; 8]).unwrap();
    for english in [true, false] {
        let lang = TemplateIo { english };
        let mut budget = ScanBudget {
            bytes: 16 + json.len() as u64,
            ..Default::default()
        };
        let (list, issues) = scan_library(Some(root), lang, &mut budget);
        assert!(list.iter().any(|t| t.id == "file:b"));
        assert!(!list.iter().any(|t| t.id == "pkg"));
        assert_eq!(budget.bytes, 0);
        assert!(budget.truncated);
        assert_eq!(issues[0], lang.limit_message());
        assert!(issues[1].contains("UTF-8"));
    }
}

#[test]
fn sorted_limits_keep_diagnostics_bounded_and_prevent_installing_into_a_partial_catalog() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("0-ignore.txt"), "irrelevant").unwrap();
    for i in (0..=MAX_CANDIDATES).rev() {
        let body = if i == 0 || i >= MAX_CANDIDATES - 1 {
            "{{BODY}}"
        } else {
            "invalid"
        };
        fs::write(root.join(format!("t{i:03}.typ")), body).unwrap();
    }
    let (en, issues) = scan_templates(Some(&root), true);
    let (zh, problems) = scan_templates(Some(&root), false);
    assert_eq!(en, zh);
    let ids: Vec<_> = en
        .iter()
        .filter(|t| !t.builtin)
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(ids, ["file:t000", "file:t255"]);
    assert_eq!(issues.len(), MAX_ISSUES);
    assert_eq!(problems.len(), MAX_ISSUES);
    assert!(issues[0].contains("64 MiB"));
    assert!(issues[1].starts_with("t001.typ"));
    assert!(issues.last().unwrap().contains("omitted"));
    assert!(problems.last().unwrap().contains("省略"));

    // Adding an earlier-sorting file would hide an existing ID on refresh.
    let incoming = dir.path().join("a.typ");
    fs::write(&incoming, "{{BODY}}").unwrap();
    assert!(import_template(&root, &incoming, true).is_err());
    assert!(create_template_copy(&root, &en[0], "new", false).is_err());
    assert!(!root.join("a.typ").exists());
    assert!(!root.join("custom-new").exists());
}

#[test]
fn package_installation_checks_the_combined_size_before_writing_files() {
    let dir = tempdir().unwrap();
    let new = dir.path().join("new");
    fs::create_dir(&new).unwrap();
    let lang = TemplateIo { english: true };
    let budget = ScanBudget {
        bytes: 10,
        ..Default::default()
    };
    assert!(
        lang.save_package(&new, "{{BODY}}", r#"{"id":"x"}"#, &budget)
            .is_err()
    );
    assert!(!new.exists());
    let mut messages = Vec::new();
    report(&mut messages, "模板".repeat(MAX_ISSUE_CHARS));
    assert_eq!(messages[0].chars().count(), MAX_ISSUE_CHARS);
    assert!(messages[0].ends_with('…'));
    let exact = "字".repeat(MAX_ISSUE_CHARS);
    report(&mut messages, exact.clone());
    assert_eq!(messages[1], exact);
}

#[test]
fn editable_copies_export_from_disk_without_the_original_files() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("library");
    let md = "# Overview\n\n> [!NOTE]\n> Sample note\n\n- [x] Done\n\n| Key | Value |\n| --- | --- |\n| A | 1 |";
    let installed = matches!(detect_typst(), TypstAvailability::Found { .. });
    let out = dir
        .path()
        .join(if installed { "test.pdf" } else { "test.typ" });
    for template in builtin_templates() {
        let copy =
            create_template_copy(&root, &template, &format!("My {}", template.id), true).unwrap();
        let mut metadata = default_metadata_for_doc(md, "Test");
        metadata.show_cover = true;
        metadata.show_toc = true;
        let result = run_typst_export(TypstExportRequest {
            markdown: md,
            source_dir: Some(dir.path()),
            output_pdf_path: &out,
            output_typ_only: !installed,
            template_id: &copy.id,
            custom_templates_dir: Some(&root),
            metadata,
            render_mermaid: None,
        })
        .unwrap_or_else(|e| panic!("{}: {e}", copy.id));
        assert_eq!(result.warning_count, 0, "{:?}", result.logs);
        assert_eq!(result.typ_source.matches("Sample note").count(), 1);
        assert!(result.typ_source.contains("Keep the BODY placeholder."));
    }
}
