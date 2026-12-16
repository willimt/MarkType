//! Shared same-volume file moves. An existing destination is never replaced.

#[cfg(windows)]
pub(crate) use marktype_win::files::move_no_replace;

#[cfg(not(windows))]
pub(crate) fn move_no_replace(
    source: &std::path::Path,
    destination: &std::path::Path,
) -> std::io::Result<()> {
    // Use the platform's no-replace rename via tempfile. The source is a
    // user file; it must survive any error, including an occupied destination.
    let mut original = tempfile::TempPath::try_from_path(source)?;
    original.disable_cleanup(true);
    original
        .persist_noclobber(destination)
        .map_err(|err| err.error)
}

#[cfg(test)]
mod tests {
    use super::move_no_replace;
    use std::fs;

    #[test]
    fn missing_parent_and_occupied_target_leave_source_and_destination_untouched() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("源文件.md");
        let occupied = root.path().join("已有文件.md");
        fs::write(&source, b"original").unwrap();
        fs::write(&occupied, b"existing").unwrap();
        for invalid in [occupied.clone(), root.path().join("missing/folder/doc.md")] {
            assert!(move_no_replace(&source, &invalid).is_err());
            assert_eq!(fs::read(&source).unwrap(), b"original");
            assert_eq!(fs::read(&occupied).unwrap(), b"existing");
        }
        let target = root.path().join("结果.md");
        move_no_replace(&source, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"original");
        assert!(!source.exists());
    }
}
