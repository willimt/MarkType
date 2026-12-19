use super::*;

fn fixture(root: &Path, file: &str) -> Workspace {
    let path = root.join(file);
    let loaded = read_markdown_file(&path).unwrap();
    Workspace {
        root: Some(root.to_owned()),
        active: 1,
        open: vec![Opened {
            id: 1,
            title: file.to_owned(),
            path: Some(path),
            sha: Some(loaded.snapshot.sha256_hex),
            revision: 0,
            blocked: false,
            buffer: Some(loaded.text.into()),
        }],
        en: true,
    }
}

#[test]
fn preview_and_commit_preserve_aliases_reference_labels_queries_bom_and_crlf() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("notes")).unwrap();
    fs::create_dir(root.join("refs")).unwrap();
    let old = root.join("notes/Old.md");
    let a = root.join("refs/first.md");
    let b = root.join("index.md");
    let source = "\u{feff}# Start\r\n\r\n[Self](./Old.md#Start) [Here](#Start)\r\n";
    let raw = "\u{feff}[前言](../notes/Old.md?type=2#Start \"标题\") [[Old#Start|别名]]\r\n\
               \r\n[ref][n] [again][n]\r\n\r\n[n]: <../notes/Old.md> 'title'\r\n";
    let ignored = "[External](https://example.org/Old.md) ![alt](Old.md)\n\n\
                   \x60[[Old]]\x60\n\n\x60\x60\x60md\n[Link](notes/Old.md)\n\x60\x60\x60";
    fs::write(&old, source).unwrap();
    fs::write(&a, raw).unwrap();
    fs::write(&b, ignored).unwrap();
    let ws = fixture(root, "notes/Old.md");
    let plan = preview(&ws, "New Name", &|| false).unwrap();
    assert_eq!(plan.changes.len(), 2);
    assert_eq!(plan.count(), 4);
    assert_eq!(fs::read_to_string(&a).unwrap(), raw);
    assert!(!plan.new.exists());
    let saved = plan.commit().unwrap();
    assert_eq!(saved.len(), 2);
    assert!(!old.exists());
    let new = root.join("notes/New Name.md");
    assert_eq!(
        fs::read_to_string(&new).unwrap(),
        source.replace("Old.md", "New%20Name.md")
    );
    assert_eq!(
        fs::read_to_string(&a).unwrap(),
        raw.replace("Old.md", "New%20Name.md")
            .replace("[[Old#", "[[New Name#")
    );
    assert_eq!(fs::read_to_string(&b).unwrap(), ignored);
    for snap in saved {
        let loaded = read_markdown_file(&snap.path).unwrap();
        assert_eq!(loaded.snapshot, snap);
    }
    assert_eq!(fs::read_dir(root.join("notes")).unwrap().count(), 1);
}

#[test]
fn markdown_shortcuts_do_not_rewrite_real_extensionless_files_or_directories() {
    for (name, directory) in [("LICENSE", false), ("assets", true)] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("refs")).unwrap();
        let entity = root.join(name);
        if directory {
            fs::create_dir(&entity).unwrap();
        } else {
            fs::write(&entity, "original license").unwrap();
        }
        let file = format!("{name}.md");
        fs::write(root.join(&file), "Note").unwrap();
        let sibling = root.join("doc.md");
        let child = root.join("refs/index.md");
        let plain = format!("[许可]({name})");
        let nested = format!("[ref](../{name}?lang=en#terms) [dir](../{name}/)");
        fs::write(&sibling, &plain).unwrap();
        fs::write(
            &child,
            format!("{nested} [note](../{file}) [[{name}|alias]]"),
        )
        .unwrap();

        let ws = fixture(root, &file);
        let plan = preview(&ws, "policy", &|| false).unwrap();
        assert_eq!(plan.count(), 2);
        plan.commit().unwrap();
        assert_eq!(fs::read_to_string(sibling).unwrap(), plain);
        assert_eq!(
            fs::read_to_string(child).unwrap(),
            format!("{nested} [note](../policy.md) [[policy|alias]]")
        );
        assert!(entity.exists());
    }
}

#[test]
fn new_shortcut_collision_forces_an_explicit_extension_and_directory_links_stay_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("old.md"), "Note").unwrap();
    fs::write(root.join("policy"), "unrelated").unwrap();
    let refs = root.join("doc.md");
    let directories = "[a](old/) [b](old.md%2F) [c](old/.)";
    fs::write(&refs, format!("[note](old#terms) {directories}")).unwrap();
    let ws = fixture(root, "old.md");
    let plan = preview(&ws, "policy", &|| false).unwrap();
    assert_eq!(plan.count(), 1);
    plan.commit().unwrap();
    assert_eq!(
        fs::read_to_string(refs).unwrap(),
        format!("[note](policy.md#terms) {directories}")
    );
}

#[test]
fn new_ambiguous_wiki_name_gets_relative_path_and_never_steals_unrelated_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for name in ["notes", "other"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    fs::write(root.join("notes/Old.md"), "First").unwrap();
    fs::write(root.join("other/New.md"), "Other").unwrap();
    fs::write(root.join("other/Ref.md"), "[[Old|alias]]").unwrap();
    let ws = fixture(root, "notes/Old.md");
    let plan = preview(&ws, "New", &|| false).unwrap();
    assert_eq!(plan.changes[1].after.as_ref(), "[[../notes/New.md|alias]]");
    fs::write(root.join("another.md"), "[[New]]").unwrap();
    assert!(preview(&ws, "New", &|| false).is_err());
    assert_eq!(
        fs::read_to_string(root.join("another.md")).unwrap(),
        "[[New]]"
    );
}

#[test]
fn reject_traversal_device_names_unreadable_documents_and_unsaved_reference_edits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let old = root.join("old.md");
    fs::write(&old, "original").unwrap();
    for bad in [
        "",
        "..",
        "../new.md",
        ".hidden",
        "dir/new.md",
        r"x\new.md",
        "name:stream",
        "CON.md",
        "LPT3",
        "new.",
        " old",
        "old.md",
    ] {
        assert!(destination(&old, bad, true).is_err(), "{bad}");
    }
    let mut ws = fixture(root, "old.md");
    let file = root.join("another.md");
    fs::write(&file, [0xff, 0xff]).unwrap();
    assert!(preview(&ws, "new", &|| false).is_err());
    fs::write(&file, "no references").unwrap();
    ws.open.push(Opened {
        id: 2,
        title: "another".into(),
        path: Some(file.clone()),
        sha: Some(read_markdown_file(&file).unwrap().snapshot.sha256_hex),
        revision: 1,
        blocked: true,
        buffer: Some("[[old]]".into()),
    });
    assert!(preview(&ws, "new", &|| false).is_err());
    ws.open[1].buffer = Some("unrelated changes".into());
    assert!(preview(&ws, "new", &|| false).is_ok());
    fs::write(&file, "[[old]]").unwrap();
    assert!(preview(&ws, "new", &|| false).is_err());
    assert_eq!(fs::read_to_string(&old).unwrap(), "original");
    assert!(!root.join("new.md").exists());
}

#[test]
fn concurrent_target_creation_and_source_change_are_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let old = root.join("old.md");
    let new = root.join("new.md");
    fs::write(&old, "original").unwrap();
    let ws = fixture(root, "old.md");
    let plan = preview(&ws, "new", &|| false).unwrap();
    fs::write(&new, "created after preview").unwrap();
    assert!(plan.commit().is_err());
    assert_eq!(fs::read_to_string(&new).unwrap(), "created after preview");
    assert_eq!(fs::read_to_string(&old).unwrap(), "original");
    let other = preview(&ws, "different", &|| false).unwrap();
    fs::write(&old, "external change").unwrap();
    assert!(other.commit().is_err());
    assert!(!other.new.exists());
    assert_eq!(fs::read_to_string(&old).unwrap(), "external change");
}

#[test]
fn references_in_an_unsaved_or_deleted_document_cannot_be_silently_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("old.md"), "Document").unwrap();
    let mut ws = fixture(root, "old.md");
    ws.open.push(Opened {
        id: 2,
        title: "Draft".into(),
        path: None,
        sha: None,
        revision: 1,
        blocked: true,
        buffer: Some("[[old]]".into()),
    });
    assert!(preview(&ws, "New", &|| false).is_err());
    ws.open[1].path = Some(root.join("deleted.md"));
    ws.open[1].buffer = Some("[Link](old.md)".into());
    assert!(preview(&ws, "New", &|| false).is_err());
    assert!(!root.join("New.md").exists());
}

#[test]
fn escaped_paths_and_encoded_delimiters_round_trip_without_rewriting_missing_relative_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("a")).unwrap();
    fs::create_dir(root.join("b")).unwrap();
    fs::write(root.join("a/Old(1).md"), "title").unwrap();
    let refs = root.join("b/ref.md");
    fs::write(
        &refs,
        r"[valid](../a/Old\(1\).md?x=1&amp;y=2#title) [missing](Old\(1\).md) [[Old(1)|go]]",
    )
    .unwrap();
    let ws = fixture(root, "a/Old(1).md");
    let plan = preview(&ws, "新 # 100%", &|| false).unwrap();
    assert_eq!(plan.count(), 2);
    assert_eq!(
        plan.changes[1].after.as_ref(),
        r"[valid](../a/新%20%23%20100%25.md?x=1&amp;y=2#title) [missing](Old\(1\).md) [[新 %23 100%25|go]]"
    );
    plan.commit().unwrap();
    assert!(root.join("a/新 # 100%.md").is_file());
}

#[test]
fn failure_on_later_reference_rolls_back_earlier_writes_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let old = root.join("old.md");
    let first = root.join("a.md");
    let second = root.join("b.md");
    let raw = "\u{feff}[[old]]\r\n";
    fs::write(&old, "original").unwrap();
    fs::write(&first, raw).unwrap();
    fs::write(&second, "See [Old](old.md)").unwrap();
    let ws = fixture(root, "old.md");
    let plan = preview(&ws, "new", &|| false).unwrap();
    assert_eq!(plan.changes.len(), 3);
    fs::write(&second, "newer version").unwrap();
    assert!(plan.commit().is_err());
    assert_eq!(fs::read_to_string(&first).unwrap(), raw);
    assert_eq!(fs::read_to_string(&second).unwrap(), "newer version");
    assert_eq!(fs::read_to_string(&old).unwrap(), "original");
    assert!(!plan.new.exists());
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[test]
fn ordinary_rename_preserves_file_identity_and_existing_hard_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let old = root.join("原稿.md");
    let alias = root.join("alias.bin");
    fs::write(&old, "original").unwrap();
    if let Err(err) = fs::hard_link(&old, &alias) {
        if err.kind() == std::io::ErrorKind::Unsupported {
            return;
        }
        panic!("cannot set up hard link: {err}");
    }
    fs::write(root.join("ref.md"), "[[原稿]]").unwrap();
    let ws = fixture(root, "原稿.md");
    let plan = preview(&ws, "新稿", &|| false).unwrap();
    let saved = plan.commit().unwrap();
    assert_eq!(saved[0].path, plan.new);
    assert_eq!(fs::read_to_string(root.join("ref.md")).unwrap(), "[[新稿]]");
    fs::write(&plan.new, "still linked").unwrap();
    assert_eq!(fs::read_to_string(&alias).unwrap(), "still linked");
}

#[test]
fn folder_move_rewrites_incoming_and_outgoing_relative_links_and_rejects_traversal() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("sub")).unwrap();
    let old = root.join("old.md");
    let target = root.join("other.md");
    let referrer = root.join("sub/ref.md");
    fs::write(&target, "# Other\n").unwrap();
    fs::write(&old, "See [Other](other.md) and [[old]]").unwrap();
    fs::write(&referrer, "Link [Old](../old.md)").unwrap();

    let ws = fixture(root, "old.md");
    assert!(preview(&ws, "../escape", &|| false).is_err());
    assert!(preview(&ws, "guides/CON.md", &|| false).is_err());

    let plan = preview(&ws, "guides/moved", &|| false).unwrap();
    assert_eq!(plan.new, root.join("guides/moved.md"));
    let saved = plan.commit().unwrap();
    assert_eq!(saved.len(), 2);
    assert!(!old.exists());
    assert_eq!(
        fs::read_to_string(root.join("guides/moved.md")).unwrap(),
        "See [Other](../other.md) and [[moved]]"
    );
    assert_eq!(
        fs::read_to_string(&referrer).unwrap(),
        "Link [Old](../guides/moved.md)"
    );
}
