//! Single-instance election and command-line path forwarding via Windows named pipes.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LaunchPayload {
    pub new_window: bool,
    pub paths: Vec<PathBuf>,
}

pub enum Election {
    Primary(InstanceGuard),
    Forwarded,
    Standalone,
}

pub struct InstanceGuard {
    #[cfg(target_os = "windows")]
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(target_os = "windows")]
    pipe_name: String,
}

#[cfg(target_os = "windows")]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        self.shutdown
            .store(true, std::sync::atomic::Ordering::SeqCst);
        win_impl::wake_pipe(&self.pipe_name);
    }
}

pub fn elect_or_forward(
    pipe_name: &str,
    new_window: bool,
    paths: &[PathBuf],
    on_receive: impl Fn(LaunchPayload) + Send + 'static,
) -> Election {
    #[cfg(target_os = "windows")]
    {
        win_impl::elect_or_forward(pipe_name, new_window, paths, on_receive)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (pipe_name, new_window, paths, on_receive);
        Election::Standalone
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::{Election, InstanceGuard, LaunchPayload};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_GENERIC_WRITE,
        FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows::core::PCWSTR;

    struct HandleGuard(HANDLE);
    unsafe impl Send for HandleGuard {}
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn wake_pipe(pipe_name: &str) {
        let pipe_w = to_wide_null(pipe_name);
        unsafe {
            if let Ok(h) = CreateFileW(
                PCWSTR(pipe_w.as_ptr()),
                FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            ) && !h.is_invalid()
            {
                let _guard = HandleGuard(h);
            }
        }
    }

    fn try_send(pipe_name: &str, payload: &LaunchPayload) -> bool {
        let pipe_w = to_wide_null(pipe_name);
        let Ok(json) = serde_json::to_vec(payload) else {
            return false;
        };
        unsafe {
            for _ in 0..3 {
                let handle = CreateFileW(
                    PCWSTR(pipe_w.as_ptr()),
                    FILE_GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                );
                match handle {
                    Ok(h) if !h.is_invalid() => {
                        let _guard = HandleGuard(h);
                        let mut written = 0u32;
                        let ok = WriteFile(h, Some(&json), Some(&mut written), None).is_ok();
                        return ok && written as usize == json.len();
                    }
                    Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                        let _ = WaitNamedPipeW(PCWSTR(pipe_w.as_ptr()), 500);
                    }
                    _ => return false,
                }
            }
            false
        }
    }

    pub fn elect_or_forward(
        pipe_name: &str,
        new_window: bool,
        paths: &[PathBuf],
        on_receive: impl Fn(LaunchPayload) + Send + 'static,
    ) -> Election {
        if new_window {
            return Election::Standalone;
        }
        let payload = LaunchPayload {
            new_window,
            paths: paths.to_vec(),
        };
        if try_send(pipe_name, &payload) {
            return Election::Forwarded;
        }

        let pipe_w = to_wide_null(pipe_name);
        let first_pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(pipe_w.as_ptr()),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                0,
                64 * 1024,
                0,
                None,
            )
        };
        if first_pipe == INVALID_HANDLE_VALUE {
            let err = windows::core::Error::from_thread();
            if err.code() == ERROR_ACCESS_DENIED.to_hresult() && try_send(pipe_name, &payload) {
                return Election::Forwarded;
            }
            return Election::Standalone;
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = shutdown.clone();
        let guard = HandleGuard(first_pipe);
        if std::thread::Builder::new()
            .name("marktype-ipc".into())
            .spawn(move || {
                // Keep the pipe guard inside the worker so Drop guarantees CloseHandle once,
                // including when thread creation fails or the shutdown loop exits.
                let guard = guard;
                while !shutdown_bg.load(Ordering::SeqCst) {
                    if let Err(err) = unsafe { ConnectNamedPipe(guard.0, None) }
                        && err.code() != ERROR_PIPE_CONNECTED.to_hresult()
                    {
                        if shutdown_bg.load(Ordering::SeqCst) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        continue;
                    }
                    if shutdown_bg.load(Ordering::SeqCst) {
                        unsafe {
                            let _ = DisconnectNamedPipe(guard.0);
                        }
                        break;
                    }
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let mut read = 0u32;
                        let ok = unsafe {
                            ReadFile(guard.0, Some(&mut chunk), Some(&mut read), None).is_ok()
                        };
                        if !ok || read == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..read as usize]);
                        if buf.len() > 1024 * 1024 {
                            break;
                        }
                    }
                    unsafe {
                        let _ = DisconnectNamedPipe(guard.0);
                    }
                    if !buf.is_empty()
                        && let Ok(req) = serde_json::from_slice::<LaunchPayload>(&buf)
                    {
                        on_receive(req);
                    }
                }
            })
            .is_err()
        {
            return Election::Standalone;
        }

        Election::Primary(InstanceGuard {
            shutdown,
            pipe_name: pipe_name.to_owned(),
        })
    }
}
