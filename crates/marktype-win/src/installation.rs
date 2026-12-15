//! Per-user MarkType installation registered by Inno Setup.

use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::w;

pub fn registered_install_dir() -> Option<PathBuf> {
    // Keep the GUID in sync with packaging/windows/setup.iss. Reading Inno's
    // own registration also works for installations made by earlier releases.
    let key = w!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{8F6C2C4E-42A1-4F3B-9B9A-6E1C4C0D2026}_is1"
    );
    let mut buffer = vec![0u16; 32768];
    let mut size = std::mem::size_of_val(buffer.as_slice()) as u32;
    // SAFETY: the two UTF-16 strings are static and NUL-terminated. The byte
    // count describes the live writable buffer for the duration of the call.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let len = buffer.iter().position(|&ch| ch == 0)?;
    let dir = PathBuf::from(OsString::from_wide(&buffer[..len]));
    dir.is_absolute().then_some(dir)
}
