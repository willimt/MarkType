use marktype::export::{decode_image_path, encode_url_path, resolve_confined_local_image};
use marktype::storage::{save_document_as, save_image_asset};
use std::fs;

#[test]
fn pasted_image_paths_survive_save_as_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.md");
    let output = dir.path().join("out/saved.md");
    let (image, rel) = save_image_asset(Some(&source), "附件 #1/100%20 (a)", b"image").unwrap();
    let url = encode_url_path(&rel);
    assert!(url.starts_with("附件%20%231/100%2520%20%28a%29/"));
    assert_eq!(decode_image_path(&format!("{url}?v=2#fragment")), rel);
    let md = format!("![alt]({url})");
    fs::write(&source, &md).unwrap();
    save_document_as(&output, &md, Some(&source), &[], false).unwrap();
    let found = resolve_confined_local_image(&url, output.parent()).unwrap();
    assert_ne!(found, image.canonicalize().unwrap());
    assert_eq!(fs::read(found).unwrap(), b"image");
}

#[test]
fn legacy_hash_folder_is_recognized_without_reinterpreting_fragments() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.md");
    let output = dir.path().join("out/saved.md");
    let (_, rel) = save_image_asset(Some(&source), "assets#1", b"image").unwrap();
    let md = format!("![alt]({rel})");
    fs::write(&source, &md).unwrap();
    save_document_as(&output, &md, Some(&source), &[], false).unwrap();
    assert!(resolve_confined_local_image(&rel, output.parent()).is_some());
    assert_eq!(
        decode_image_path("assets/diagram.svg#part"),
        "assets/diagram.svg"
    );
    assert_eq!(decode_image_path("a%23b%3Fc.png?v=2#x"), "a#b?c.png");
}
