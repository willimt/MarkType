//! Same-volume atomic moves for archiving files without replacing a destination.

use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW},
    core::PCWSTR,
};

/// Resolve the existing parent so long paths retain Windows' extended-length
/// prefix. The last component is never followed and may not exist yet.
fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let full = parent.canonicalize()?.join(name);
    let mut wide: Vec<u16> = full.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    Ok(wide)
}

/// Move a file to a free name on the same volume. A competing writer that
/// creates the destination first wins, even between validation and this call.
pub fn move_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    let source = wide_path(source)?;
    let destination = wide_path(destination)?;
    // SAFETY: both buffers are NUL-terminated UTF-16 and live for the call.
    // With neither REPLACE_EXISTING nor COPY_ALLOWED set, the kernel refuses
    // collisions and cross-volume moves instead of copying and deleting.
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|e| io::Error::from_raw_os_error(e.code().0 & 0xffff))
}
