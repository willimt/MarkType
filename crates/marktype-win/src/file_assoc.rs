//! HKCU `.md` / `.markdown` file association helpers (pure key-plan + Windows registry writer).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryEntry {
    pub subkey: String,
    pub value_name: Option<String>,
    pub value_data: String,
}

pub const PROG_ID: &str = "MarkType.Markdown";

pub fn build_association_plan(exe_path: &str) -> Vec<RegistryEntry> {
    let command = format!("\"{}\" \"%1\"", exe_path);
    let icon = format!("\"{}\",0", exe_path);
    vec![
        RegistryEntry {
            subkey: format!("Software\\Classes\\{PROG_ID}"),
            value_name: None,
            value_data: "Markdown Document (MarkType)".into(),
        },
        RegistryEntry {
            subkey: format!("Software\\Classes\\{PROG_ID}\\DefaultIcon"),
            value_name: None,
            value_data: icon,
        },
        RegistryEntry {
            subkey: format!("Software\\Classes\\{PROG_ID}\\shell\\open\\command"),
            value_name: None,
            value_data: command,
        },
        RegistryEntry {
            subkey: "Software\\Classes\\.md\\OpenWithProgids".into(),
            value_name: Some(PROG_ID.into()),
            value_data: String::new(),
        },
        RegistryEntry {
            subkey: "Software\\Classes\\.markdown\\OpenWithProgids".into(),
            value_name: Some(PROG_ID.into()),
            value_data: String::new(),
        },
    ]
}

pub fn register_hkcu_associations(exe_path: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::register(exe_path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exe_path;
        Ok(())
    }
}

pub fn unregister_hkcu_associations() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::unregister()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::{PROG_ID, build_association_plan};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
    };
    use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    use windows::core::PCWSTR;

    struct RegKeyGuard(HKEY);
    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn register(exe_path: &str) -> Result<(), String> {
        let plan = build_association_plan(exe_path);
        unsafe {
            for entry in plan {
                let subkey_w = to_wide_null(&entry.subkey);
                let mut hkey = HKEY::default();
                let status = RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey_w.as_ptr()),
                    None,
                    None,
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut hkey,
                    None,
                );
                if status != ERROR_SUCCESS {
                    return Err(format!(
                        "RegCreateKeyExW failed for {}: {:?}",
                        entry.subkey, status
                    ));
                }
                let _guard = RegKeyGuard(hkey);
                let val_name_w = entry.value_name.as_deref().map(to_wide_null);
                let val_data_w = to_wide_null(&entry.value_data);
                let byte_len = (val_data_w.len() * std::mem::size_of::<u16>()) as u32;
                let data_bytes =
                    std::slice::from_raw_parts(val_data_w.as_ptr() as *const u8, byte_len as usize);
                let status = RegSetValueExW(
                    hkey,
                    val_name_w
                        .as_ref()
                        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
                    None,
                    REG_SZ,
                    Some(data_bytes),
                );
                if status != ERROR_SUCCESS {
                    return Err(format!(
                        "RegSetValueExW failed for {}: {:?}",
                        entry.subkey, status
                    ));
                }
            }
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
        Ok(())
    }

    pub fn unregister() -> Result<(), String> {
        unsafe {
            let prog_subkey = to_wide_null(&format!("Software\\Classes\\{PROG_ID}"));
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(prog_subkey.as_ptr()));
            for ext in [".md", ".markdown"] {
                let open_with = to_wide_null(&format!("Software\\Classes\\{ext}\\OpenWithProgids"));
                let mut hkey = HKEY::default();
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(open_with.as_ptr()),
                    None,
                    KEY_SET_VALUE,
                    &mut hkey,
                ) == ERROR_SUCCESS
                {
                    let _guard = RegKeyGuard(hkey);
                    let val_w = to_wide_null(PROG_ID);
                    let _ = RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr()));
                }
            }
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn association_plan_builds_expected_hkcu_keys() {
        let plan = build_association_plan(r"C:\Program Files\MarkType\marktype.exe");
        assert!(
            plan.iter()
                .any(|e| e.subkey == r"Software\Classes\.md\OpenWithProgids"
                    && e.value_name.as_deref() == Some(PROG_ID))
        );
        assert!(plan.iter().any(
            |e| e.subkey == r"Software\Classes\.markdown\OpenWithProgids"
                && e.value_name.as_deref() == Some(PROG_ID)
        ));
        assert!(
            plan.iter()
                .any(|e| e.subkey.ends_with(r"\shell\open\command")
                    && e.value_data.contains("marktype.exe"))
        );
    }
}
