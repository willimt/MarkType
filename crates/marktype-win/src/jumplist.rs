//! Windows JumpList and AppUserModelID helpers.

use std::path::PathBuf;

pub fn set_app_user_model_id(app_id: &str) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
        use windows::core::PCWSTR;
        let w: Vec<u16> = app_id.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(w.as_ptr()));
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app_id;
}

pub fn sync_recent_jumplist(
    app_id: &str,
    exe_path: &std::path::Path,
    paths: &[PathBuf],
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::sync(app_id, exe_path, paths)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app_id, exe_path, paths);
        Ok(())
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, ShellLink,
    };
    use windows::core::{GUID, Interface, PCWSTR};

    const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9),
        pid: 2,
    };

    struct ComInitGuard(bool);
    impl Drop for ComInitGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn make_shell_link(exe_path: &Path, doc_path: &Path) -> windows::core::Result<IShellLinkW> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let exe_w = to_wide_null(&exe_path.to_string_lossy());
            let arg_w = to_wide_null(&format!("\"{}\"", doc_path.to_string_lossy()));
            link.SetPath(PCWSTR(exe_w.as_ptr()))?;
            link.SetArguments(PCWSTR(arg_w.as_ptr()))?;
            link.SetIconLocation(PCWSTR(exe_w.as_ptr()), 0)?;
            let title = doc_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Document");
            let store: IPropertyStore = link.cast()?;
            let pv = PROPVARIANT::from(title);
            store.SetValue(&PKEY_TITLE, &pv)?;
            store.Commit()?;
            Ok(link)
        }
    }

    pub fn sync(app_id: &str, exe_path: &Path, paths: &[PathBuf]) -> Result<(), String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _com = ComInitGuard(hr.is_ok());

            let list: ICustomDestinationList =
                CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("CoCreateInstance DestinationList failed: {e}"))?;
            let id_w = to_wide_null(app_id);
            let _ = list.SetAppID(PCWSTR(id_w.as_ptr()));
            let mut max_slots = 0u32;
            let _removed: IObjectArray = list
                .BeginList(&mut max_slots)
                .map_err(|e| format!("BeginList failed: {e}"))?;

            let collection: IObjectCollection =
                CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER).map_err(
                    |e| format!("CoCreateInstance EnumerableObjectCollection failed: {e}"),
                )?;

            let limit = (max_slots as usize).clamp(1, 12);
            let mut added_count = 0usize;
            for p in paths.iter().filter(|p| p.exists()).take(limit) {
                if let Ok(link) = make_shell_link(exe_path, p)
                    && collection.AddObject(&link).is_ok()
                {
                    added_count += 1;
                }
            }

            let arr: IObjectArray = collection
                .cast()
                .map_err(|e| format!("Cast IObjectArray failed: {e}"))?;
            if added_count > 0 {
                let cat_w = to_wide_null("Recent Documents");
                let _ = list.AppendCategory(PCWSTR(cat_w.as_ptr()), &arr);
            }
            list.CommitList()
                .map_err(|e| format!("CommitList failed: {e}"))?;
            Ok(())
        }
    }
}
