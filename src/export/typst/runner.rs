//! Typst CLI detection and headless PDF compilation runner.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{OnceLock, RwLock};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static CUSTOM_TYPST_BIN: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Configure an explicit Typst CLI executable path from user preferences.
pub fn set_custom_typst_bin_path(path: Option<&str>) {
    let next = path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    if let Ok(mut guard) = CUSTOM_TYPST_BIN.write() {
        *guard = next;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypstAvailability {
    Checking,
    Found { path: PathBuf, version: String },
    Missing,
}

pub fn detect_typst() -> TypstAvailability {
    let configured = CUSTOM_TYPST_BIN.read().ok().and_then(|guard| guard.clone());
    detect_typst_with_override(configured.as_deref().and_then(|p| p.to_str()))
}

pub fn detect_typst_with_override(custom_path: Option<&str>) -> TypstAvailability {
    let mut candidates = Vec::new();
    if let Some(raw) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if p.is_file() {
            candidates.push(p);
        }
    }
    if let Ok(env_bin) = std::env::var("MARKTYPE_TYPST_BIN") {
        let p = PathBuf::from(env_bin);
        if p.is_file() {
            candidates.push(p);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let bundled = dir
            .join("tools")
            .join(if cfg!(windows) { "typst.exe" } else { "typst" });
        if bundled.is_file() {
            candidates.push(bundled);
        }
    }
    candidates.push(PathBuf::from(if cfg!(windows) {
        "typst.exe"
    } else {
        "typst"
    }));

    for bin in candidates {
        let mut cmd = Command::new(&bin);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(output) = cmd.output()
            && output.status.success()
        {
            let ver = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            return TypstAvailability::Found {
                path: bin,
                version: ver,
            };
        }
    }
    TypstAvailability::Missing
}

pub fn compile_typst_to_pdf(
    typst_bin: &Path,
    typ_input_path: &Path,
    pdf_output_path: &Path,
) -> Result<Vec<String>, String> {
    let mut cmd = Command::new(typst_bin);
    cmd.arg("compile")
        .arg(typ_input_path)
        .arg(pdf_output_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to launch typst binary: {e}"))?;
    let stderr_str = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let stdout_str = String::from_utf8_lossy(&output.stdout).trim().to_owned();

    if !output.status.success() {
        let detail = if !stderr_str.is_empty() {
            stderr_str
        } else {
            stdout_str
        };
        return Err(format!("Typst compilation failed:\n{detail}"));
    }

    let mut notes = Vec::new();
    if !stderr_str.is_empty() {
        notes.extend(stderr_str.lines().map(ToOwned::to_owned));
    }
    Ok(notes)
}

pub fn installed_typst_fonts() -> Option<&'static HashSet<String>> {
    static FONTS: OnceLock<Option<HashSet<String>>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let TypstAvailability::Found { path, .. } = detect_typst() else {
                return None;
            };
            let mut cmd = Command::new(path);
            cmd.arg("fonts")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let output = cmd.output().ok()?;
            if !output.status.success() {
                return None;
            }
            let set: HashSet<String> = String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(|line| line.trim().to_ascii_lowercase())
                .filter(|line| !line.is_empty())
                .collect();
            (!set.is_empty()).then_some(set)
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_typst_with_override_handles_empty_or_missing_paths() {
        // Empty or nonexistent custom overrides fall back cleanly without panicking
        // and never claim the missing path was Found.
        let missing = r"Z:\definitely_missing_marktype_dir\typst.exe";
        for ov in [None, Some(""), Some("   "), Some(missing)] {
            let res = detect_typst_with_override(ov);
            assert!(!matches!(res, TypstAvailability::Checking));
            if let TypstAvailability::Found { path, .. } = res {
                assert_ne!(path, Path::new(missing));
            }
        }
    }
}
