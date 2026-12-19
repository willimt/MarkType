//! Native window helpers for custom client-side title bar controls on Windows.

use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsZoomed, SW_MAXIMIZE, SW_NORMAL,
    ShowWindowAsync,
};

/// Toggle maximize/restore on the foreground window if it belongs to this process.
pub fn toggle_active_window_maximize() {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != GetCurrentProcessId() {
            return;
        }
        let cmd = if IsZoomed(hwnd).as_bool() {
            SW_NORMAL
        } else {
            SW_MAXIMIZE
        };
        let _ = ShowWindowAsync(hwnd, cmd);
    }
}
