//! Desktop online-update service: GitHub Releases HTTP client, streaming
//! download with progress & cancellation, SHA-256 verification, Zip-Slip-safe
//! extraction, startup cleanup, and detached PowerShell installer/swapper.

use crate::i18n::UiLanguage;
use crate::updater::{
    CURRENT_VERSION, DEFAULT_RELEASES_API_URL, InstallKind, RAW_GITHUB_REPO_BASE_URL,
    RELEASE_NOTES_ASSET_NAME, RELEASES_LATEST_WEB_URL, RELEASES_PAGE_URL, ReleaseInfo, SemVer,
    build_fallback_release_info, is_allowed_update_url, is_update_available,
    parse_content_range_total, parse_github_release, parse_release_tag_from_redirect,
    parse_sha256_manifest, sanitize_fallback_release_notes, sanitize_version_dir_name,
};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

const MAX_RELEASE_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_RELEASE_NOTES_BYTES: u64 = 256 * 1024;
const MAX_SHA256_FILE_BYTES: u64 = 64 * 1024;
const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;
const IO_CHUNK_BYTES: usize = 64 * 1024;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[cfg(target_os = "windows")]
const APPLY_UPDATE_PS1: &str = include_str!("../../scripts/apply-update.ps1");

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    NoReleaseYet,
    RateLimited,
    Network(String),
    Parse(String),
    NoCompatibleAsset,
    MissingChecksum,
    ChecksumMismatch { expected: String, actual: String },
    Cancelled,
    InstallDirNotWritable(String),
    ExtractFailed(String),
    LaunchFailed(String),
}

impl UpdateError {
    pub fn localized(&self, lang: UiLanguage) -> String {
        let en = lang.is_english();
        match self {
            Self::NoReleaseYet => if en {
                "No published GitHub Release was found yet."
            } else {
                "尚未检测到已发布的正式 GitHub Release。"
            }
            .into(),
            Self::RateLimited => if en {
                "GitHub API rate limit exceeded. Please try again later or open the release page."
            } else {
                "GitHub API 请求频率受限，请稍后重试或前往发布页下载。"
            }
            .into(),
            Self::Network(detail) => if en {
                format!("Network error while checking or downloading update: {detail}")
            } else {
                format!("检查或下载更新时发生网络错误：{detail}")
            },
            Self::Parse(detail) => if en {
                format!("Failed to parse release metadata: {detail}")
            } else {
                format!("解析版本发布信息失败：{detail}")
            },
            Self::NoCompatibleAsset => if en {
                "No compatible Windows x64 update package was found in this release."
            } else {
                "当前发布版本未包含适配的 Windows x64 更新包。"
            }
            .into(),
            Self::MissingChecksum => if en {
                "SHA-256 checksum file is missing or invalid; automatic install was aborted for safety."
            } else {
                "缺少或无法解析 SHA-256 校验文件，出于安全原因已中止自动安装。"
            }
            .into(),
            Self::ChecksumMismatch { expected, actual } => if en {
                format!(
                    "SHA-256 checksum mismatch (expected {}…, got {}…).",
                    &expected[..expected.len().min(12)],
                    &actual[..actual.len().min(12)]
                )
            } else {
                format!(
                    "SHA-256 校验失败（期望 {}…，实际 {}…）。",
                    &expected[..expected.len().min(12)],
                    &actual[..actual.len().min(12)]
                )
            },
            Self::Cancelled => if en {
                "Update download was cancelled."
            } else {
                "已取消下载更新。"
            }
            .into(),
            Self::InstallDirNotWritable(dir) => if en {
                format!("Application directory is not writable ({dir}). Please update manually or install to a user-writable folder.")
            } else {
                format!("当前程序目录不可写（{dir}），请手动更新或移至可写目录。")
            },
            Self::ExtractFailed(detail) => if en {
                format!("Failed to extract portable update archive: {detail}")
            } else {
                format!("解压便携版更新包失败：{detail}")
            },
            Self::LaunchFailed(detail) => if en {
                format!("Failed to launch update helper: {detail}")
            } else {
                format!("启动更新程序失败：{detail}")
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct DownloadProgress {
    pub downloaded: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
    pub cancel: Arc<AtomicBool>,
}

impl DownloadProgress {
    pub fn new(total_hint: u64) -> Self {
        Self {
            downloaded: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(total_hint)),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn snapshot(&self) -> (u64, u64) {
        (
            self.downloaded.load(Ordering::Relaxed),
            self.total.load(Ordering::Relaxed),
        )
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Debug)]
pub struct StagedUpdate {
    pub release: ReleaseInfo,
    pub install_kind: InstallKind,
    pub staged_path: PathBuf,
    /// Digest of the executable, after download and package verification.
    pub sha256: String,
}

#[derive(Clone, Debug)]
pub enum UpdateState {
    Idle,
    Checking {
        manual: bool,
    },
    UpToDate {
        checked_at: String,
    },
    NoReleaseYet,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        progress: DownloadProgress,
    },
    ReadyToInstall(StagedUpdate),
    Error {
        message: String,
        release: Option<ReleaseInfo>,
    },
}

impl UpdateState {
    pub fn join_check(&mut self, manual: bool) -> bool {
        if let Self::Checking { manual: requested } = self {
            *requested |= manual;
            return true;
        }
        false
    }

    /// Use the current intent, as a manual check can join an automatic one.
    /// Only background discoveries need a separate toast.
    pub fn finish_check(
        &mut self,
        result: Result<Option<ReleaseInfo>, UpdateError>,
        skipped: Option<&str>,
        language: UiLanguage,
    ) -> Option<String> {
        let Self::Checking { manual } = *self else {
            return None;
        };
        let mut announce = None;
        *self = match result {
            Ok(Some(release)) => {
                let version = release.version.to_string();
                if !manual && skipped == Some(version.as_str()) {
                    Self::Idle
                } else {
                    if !manual {
                        announce = Some(version);
                    }
                    Self::Available(release)
                }
            }
            _ if !manual => Self::Idle,
            Ok(None) => Self::UpToDate {
                checked_at: chrono::Local::now().format("%H:%M").to_string(),
            },
            Err(UpdateError::NoReleaseYet) => Self::NoReleaseYet,
            Err(err) => Self::Error {
                message: err.localized(language),
                release: None,
            },
        };
        announce
    }
}

pub fn default_updates_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("MarkType").join("updates"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|p| p.join("Library/Caches/MarkType/updates"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|p| p.join(".cache"))
        })
        .map(|p| p.join("marktype/updates"));

    base.unwrap_or_else(|| std::env::temp_dir().join("marktype-updates"))
}

/// Only prune the application-owned cache. The updater that created a
/// portable backup is responsible for retiring it after startup confirmation.
pub fn cleanup_old_updates(updates_dir: &Path) {
    for name in ["apply-update.ps1", "extract-update.ps1"] {
        let script_path = updates_dir.join(name);
        if script_path.is_file() {
            let _ = fs::remove_file(&script_path);
        }
    }

    let Some(cur_ver) = SemVer::parse(CURRENT_VERSION) else {
        return;
    };
    let Ok(entries) = fs::read_dir(updates_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if let Some(dir_ver) = SemVer::parse(&name.to_string_lossy())
            && dir_ver <= cur_ver
        {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

fn resolve_api_endpoint() -> (String, bool, bool) {
    match std::env::var("MARKTYPE_UPDATE_URL") {
        Ok(val) if !val.trim().is_empty() => (val.trim().to_owned(), true, false),
        _ => (DEFAULT_RELEASES_API_URL.to_owned(), false, true),
    }
}

#[derive(Clone, Copy)]
struct WebFallbackEndpoints<'a> {
    latest_url: &'a str,
    base_releases_url: &'a str,
    raw_repo_base_url: &'a str,
}

/// Query GitHub Releases for a newer version than `CURRENT_VERSION`.
/// Falls back to `github.com/<repo>/releases/latest` HTTP redirect if `api.github.com` hits IP rate limits.
pub fn check_latest_release(install_kind: InstallKind) -> Result<Option<ReleaseInfo>, UpdateError> {
    let (url, allow_localhost, is_default_github_api) = resolve_api_endpoint();
    let web_fallback = is_default_github_api.then_some(WebFallbackEndpoints {
        latest_url: RELEASES_LATEST_WEB_URL,
        base_releases_url: RELEASES_PAGE_URL,
        raw_repo_base_url: RAW_GITHUB_REPO_BASE_URL,
    });
    check_latest_release_with_endpoints(&url, web_fallback, install_kind, allow_localhost)
}

fn check_latest_release_with_endpoints(
    api_url: &str,
    web_fallback: Option<WebFallbackEndpoints<'_>>,
    install_kind: InstallKind,
    allow_localhost: bool,
) -> Result<Option<ReleaseInfo>, UpdateError> {
    match check_latest_release_via_api(api_url, install_kind, allow_localhost) {
        Err(UpdateError::RateLimited) => {
            if let Some(endpoints) = web_fallback {
                check_latest_release_via_web(endpoints, install_kind, allow_localhost)
            } else {
                Err(UpdateError::RateLimited)
            }
        }
        other => other,
    }
}

fn check_latest_release_via_api(
    url: &str,
    install_kind: InstallKind,
    allow_localhost: bool,
) -> Result<Option<ReleaseInfo>, UpdateError> {
    if !is_allowed_update_url(url, allow_localhost) {
        return Err(UpdateError::Network(
            "Disallowed update endpoint URL".into(),
        ));
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .https_only(!allow_localhost)
        .http_status_as_error(false)
        .build()
        .into();

    let mut resp = agent
        .get(url)
        .header("User-Agent", &format!("MarkType/{CURRENT_VERSION}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    if status == 404 {
        return Err(UpdateError::NoReleaseYet);
    }
    if status == 429 || status == 403 {
        return Err(UpdateError::RateLimited);
    }
    if !(200..300).contains(&status) {
        return Err(UpdateError::Network(format!("HTTP {status}")));
    }

    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_RELEASE_JSON_BYTES)
        .read_to_vec()
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    let body_str =
        String::from_utf8(bytes).map_err(|e| UpdateError::Parse(format!("Invalid UTF-8: {e}")))?;

    let release = parse_github_release(&body_str, install_kind).map_err(UpdateError::Parse)?;
    if is_update_available(CURRENT_VERSION, &release.version) {
        Ok(Some(release))
    } else {
        Ok(None)
    }
}

fn fetch_markdown_notes(url: &str, allow_localhost: bool) -> Option<String> {
    if !is_allowed_update_url(url, allow_localhost) {
        return None;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .https_only(!allow_localhost)
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .header("User-Agent", &format!("MarkType/{CURRENT_VERSION}"))
        .header("Accept", "text/plain, text/markdown;q=0.9, */*;q=0.1")
        .call()
        .ok()?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return None;
    }
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_RELEASE_NOTES_BYTES)
        .read_to_vec()
        .ok()?;
    let raw = String::from_utf8(bytes).ok()?;
    let notes = sanitize_fallback_release_notes(&raw);
    (!notes.is_empty()).then_some(notes)
}

fn check_latest_release_via_web(
    endpoints: WebFallbackEndpoints<'_>,
    install_kind: InstallKind,
    allow_localhost: bool,
) -> Result<Option<ReleaseInfo>, UpdateError> {
    let WebFallbackEndpoints {
        latest_url,
        base_releases_url,
        raw_repo_base_url,
    } = endpoints;
    if !is_allowed_update_url(latest_url, allow_localhost)
        || !is_allowed_update_url(base_releases_url, allow_localhost)
    {
        return Err(UpdateError::Network(
            "Disallowed update endpoint URL".into(),
        ));
    }

    let no_redirect_agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .https_only(!allow_localhost)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .into();

    let resp = no_redirect_agent
        .get(latest_url)
        .header("User-Agent", &format!("MarkType/{CURRENT_VERSION}"))
        .header("Accept", "text/html")
        .call()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    if status == 404 {
        return Err(UpdateError::NoReleaseYet);
    }
    if status == 429 {
        return Err(UpdateError::RateLimited);
    }
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(UpdateError::Network(format!("HTTP {status}")));
    }

    let location = resp
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| UpdateError::Parse("Missing redirect location header".into()))?;
    let Some(tag_name) = parse_release_tag_from_redirect(location).map_err(UpdateError::Parse)?
    else {
        return Err(UpdateError::NoReleaseYet);
    };

    let version = SemVer::parse(&tag_name)
        .ok_or_else(|| UpdateError::Parse(format!("Invalid release tag version: {tag_name}")))?;
    if !version.pre.is_empty() {
        return Err(UpdateError::NoReleaseYet);
    }
    if !is_update_available(CURRENT_VERSION, &version) {
        return Ok(None);
    }

    let base = base_releases_url.trim_end_matches('/');
    let (pkg_name, sha_name) = install_kind.expected_asset_names();
    let pkg_url = format!("{base}/download/{tag_name}/{pkg_name}");
    let sha_url = format!("{base}/download/{tag_name}/{sha_name}");

    let probe_agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .https_only(!allow_localhost)
        .http_status_as_error(false)
        .build()
        .into();

    let pkg_size =
        probe_asset_availability(&probe_agent, &no_redirect_agent, &pkg_url, allow_localhost);
    let sha_exists =
        probe_asset_availability(&probe_agent, &no_redirect_agent, &sha_url, allow_localhost)
            .is_some();

    let raw_notes_url = format!(
        "{}/{tag_name}/docs/releases/{tag_name}.md",
        raw_repo_base_url.trim_end_matches('/')
    );
    let asset_notes_url = format!("{base}/download/{tag_name}/{RELEASE_NOTES_ASSET_NAME}");
    let notes = fetch_markdown_notes(&raw_notes_url, allow_localhost)
        .or_else(|| fetch_markdown_notes(&asset_notes_url, allow_localhost))
        .unwrap_or_default();

    let release = build_fallback_release_info(
        &tag_name,
        install_kind,
        base_releases_url,
        pkg_size,
        sha_exists,
        &notes,
        allow_localhost,
    )
    .map_err(UpdateError::Parse)?;
    Ok(Some(release))
}

fn probe_asset_availability(
    probe_agent: &ureq::Agent,
    no_redirect_agent: &ureq::Agent,
    url: &str,
    allow_localhost: bool,
) -> Option<u64> {
    if !is_allowed_update_url(url, allow_localhost) {
        return None;
    }
    if let Ok(resp) = probe_agent
        .get(url)
        .header("User-Agent", &format!("MarkType/{CURRENT_VERSION}"))
        .header("Range", "bytes=0-0")
        .call()
    {
        let status = resp.status().as_u16();
        if status == 206 {
            let len = resp
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_total)
                .unwrap_or(0);
            return Some(len);
        }
        if (200..300).contains(&status) {
            let len = resp
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(0);
            return Some(len);
        }
        if status == 416 {
            return Some(0);
        }
        if status == 404 {
            return None;
        }
    }

    // Some presigned object-storage mirrors reject GET Range or cross-method probing;
    // verify at least the initial GitHub release redirect/endpoint without following CDN redirects.
    let head_resp = no_redirect_agent
        .head(url)
        .header("User-Agent", &format!("MarkType/{CURRENT_VERSION}"))
        .call()
        .ok()?;
    let status = head_resp.status().as_u16();
    if (200..300).contains(&status) || matches!(status, 301 | 302 | 303 | 307 | 308) {
        Some(0)
    } else {
        None
    }
}

pub fn verify_file_sha256(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; IO_CHUNK_BYTES];
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn download_and_stage_update(
    release: &ReleaseInfo,
    progress: &DownloadProgress,
) -> Result<StagedUpdate, UpdateError> {
    if !cfg!(target_os = "windows") {
        return Err(UpdateError::NoCompatibleAsset);
    }
    let Some(pkg) = &release.package_asset else {
        return Err(UpdateError::NoCompatibleAsset);
    };
    let Some(sha_asset) = &release.sha256_asset else {
        return Err(UpdateError::MissingChecksum);
    };

    let (_, allow_localhost, _) = resolve_api_endpoint();
    if !is_allowed_update_url(&sha_asset.browser_download_url, allow_localhost)
        || !is_allowed_update_url(&pkg.browser_download_url, allow_localhost)
    {
        return Err(UpdateError::Network(
            "Disallowed release asset download URL".into(),
        ));
    }

    if progress.is_cancelled() {
        return Err(UpdateError::Cancelled);
    }
    let expected_sha =
        fetch_expected_sha256(&sha_asset.browser_download_url, &pkg.name, allow_localhost)?;
    if progress.is_cancelled() {
        return Err(UpdateError::Cancelled);
    }

    let ver_dir =
        default_updates_dir().join(sanitize_version_dir_name(&release.version.to_string()));
    fs::create_dir_all(&ver_dir).map_err(|e| UpdateError::Network(e.to_string()))?;

    let pkg_filename = Path::new(&pkg.name)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(UpdateError::NoCompatibleAsset)?;
    let target_file = ver_dir.join(pkg_filename);

    let already_valid = target_file.is_file()
        && verify_file_sha256(&target_file)
            .ok()
            .as_deref()
            .is_some_and(|actual| actual == expected_sha);

    if already_valid {
        let sz = fs::metadata(&target_file)
            .map(|m| m.len())
            .unwrap_or(pkg.size);
        progress.total.store(sz, Ordering::Relaxed);
        progress.downloaded.store(sz, Ordering::Relaxed);
    } else {
        download_package_verified(
            &pkg.browser_download_url,
            &target_file,
            &expected_sha,
            pkg.size,
            allow_localhost,
            progress,
        )?;
    }

    match release.install_kind {
        InstallKind::Installer => {
            if !has_mz_header(&target_file) {
                return Err(UpdateError::ExtractFailed(
                    "Downloaded installer is not a valid Windows executable".into(),
                ));
            }
            Ok(StagedUpdate {
                release: release.clone(),
                install_kind: InstallKind::Installer,
                staged_path: target_file,
                sha256: expected_sha,
            })
        }
        InstallKind::Portable => {
            if progress.is_cancelled() {
                return Err(UpdateError::Cancelled);
            }
            let extract_dir = ver_dir.join("extracted");
            if extract_dir.exists() {
                let _ = fs::remove_dir_all(&extract_dir);
            }
            fs::create_dir_all(&extract_dir)
                .map_err(|e| UpdateError::ExtractFailed(e.to_string()))?;
            extract_portable_zip_windows(&target_file, &extract_dir)?;

            let extracted_exe = extract_dir.join("marktype.exe");
            if !extracted_exe.is_file() || !has_mz_header(&extracted_exe) {
                return Err(UpdateError::ExtractFailed(
                    "Portable archive did not contain a valid marktype.exe".into(),
                ));
            }
            let sha256 = verify_file_sha256(&extracted_exe).map_err(UpdateError::ExtractFailed)?;

            Ok(StagedUpdate {
                release: release.clone(),
                install_kind: InstallKind::Portable,
                staged_path: extracted_exe,
                sha256,
            })
        }
    }
}

fn fetch_expected_sha256(
    url: &str,
    expected_filename: &str,
    allow_localhost: bool,
) -> Result<String, UpdateError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .https_only(!allow_localhost)
        .http_status_as_error(false)
        .build()
        .into();

    let mut resp = agent
        .get(url)
        .header("User-Agent", &format!("MarkType/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    if status == 404 {
        return Err(UpdateError::MissingChecksum);
    }
    if !(200..300).contains(&status) {
        return Err(UpdateError::Network(format!("HTTP {status}")));
    }
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_SHA256_FILE_BYTES)
        .read_to_vec()
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    let raw = String::from_utf8_lossy(&bytes);
    parse_sha256_manifest(&raw, expected_filename).ok_or(UpdateError::MissingChecksum)
}

fn download_package_verified(
    url: &str,
    target_file: &Path,
    expected_sha: &str,
    size_hint: u64,
    allow_localhost: bool,
    progress: &DownloadProgress,
) -> Result<(), UpdateError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .https_only(!allow_localhost)
        .http_status_as_error(false)
        .build()
        .into();

    let mut resp = agent
        .get(url)
        .header("User-Agent", &format!("MarkType/{CURRENT_VERSION}"))
        .call()
        .map_err(|e| UpdateError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(UpdateError::Network(format!("HTTP {status}")));
    }

    let content_len = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(size_hint);
    if content_len > MAX_PACKAGE_BYTES {
        return Err(UpdateError::Network(
            "Update package exceeds 256 MiB safety limit".into(),
        ));
    }
    if content_len > 0 {
        progress.total.store(content_len, Ordering::Relaxed);
    }
    progress.downloaded.store(0, Ordering::Relaxed);

    let mut part_os = target_file.as_os_str().to_os_string();
    part_os.push(".part");
    let part_path = PathBuf::from(part_os);
    if part_path.exists() {
        let _ = fs::remove_file(&part_path);
    }

    let mut out = File::create(&part_path).map_err(|e| UpdateError::Network(e.to_string()))?;
    let mut reader = resp.body_mut().as_reader();
    let mut hasher = Sha256::new();
    let mut buf = [0u8; IO_CHUNK_BYTES];
    let mut total_written = 0u64;

    loop {
        if progress.is_cancelled() {
            drop(out);
            let _ = fs::remove_file(&part_path);
            return Err(UpdateError::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) => {
                drop(out);
                let _ = fs::remove_file(&part_path);
                return Err(UpdateError::Network(err.to_string()));
            }
        };
        total_written = total_written.saturating_add(n as u64);
        if total_written > MAX_PACKAGE_BYTES {
            drop(out);
            let _ = fs::remove_file(&part_path);
            return Err(UpdateError::Network(
                "Update package exceeded 256 MiB safety limit".into(),
            ));
        }
        if let Err(err) = out.write_all(&buf[..n]) {
            drop(out);
            let _ = fs::remove_file(&part_path);
            return Err(UpdateError::Network(err.to_string()));
        }
        hasher.update(&buf[..n]);
        progress.downloaded.store(total_written, Ordering::Relaxed);
    }

    out.flush()
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    drop(out);

    let actual_sha = hex::encode(hasher.finalize());
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&part_path);
        return Err(UpdateError::ChecksumMismatch {
            expected: expected_sha.to_owned(),
            actual: actual_sha,
        });
    }

    if target_file.exists() {
        let _ = fs::remove_file(target_file);
    }
    fs::rename(&part_path, target_file).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        UpdateError::Network(e.to_string())
    })?;
    Ok(())
}

fn has_mz_header(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic).is_ok() && &magic == b"MZ"
}

#[cfg(target_os = "windows")]
fn extract_portable_zip_windows(zip_path: &Path, dest_dir: &Path) -> Result<(), UpdateError> {
    let script = r#"param([string]$ZipPath, [string]$DestDir)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$destFull = [System.IO.Path]::GetFullPath($DestDir)
if (-not $destFull.EndsWith('\')) { $destFull += '\' }
$zip = [System.IO.Compression.ZipFile]::OpenRead($ZipPath)
try {
    foreach ($entry in $zip.Entries) {
        if ([string]::IsNullOrEmpty($entry.Name)) { continue }
        $target = [System.IO.Path]::GetFullPath((Join-Path $destFull $entry.FullName))
        if (-not $target.StartsWith($destFull, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "Blocked unsafe archive entry: $($entry.FullName)"
        }
        $parent = [System.IO.Path]::GetDirectoryName($target)
        if ($parent -and -not (Test-Path -LiteralPath $parent)) {
            [System.IO.Directory]::CreateDirectory($parent) | Out-Null
        }
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
    }
} finally {
    $zip.Dispose()
}
"#;
    let script_path = dest_dir
        .parent()
        .unwrap_or(dest_dir)
        .join("extract-update.ps1");
    fs::write(&script_path, script.as_bytes())
        .map_err(|e| UpdateError::ExtractFailed(e.to_string()))?;

    let output_res = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script_path.to_string_lossy(),
            "-ZipPath",
            &zip_path.to_string_lossy(),
            "-DestDir",
            &dest_dir.to_string_lossy(),
        ])
        .output();

    let _ = fs::remove_file(&script_path);
    let output = output_res.map_err(|e| UpdateError::ExtractFailed(e.to_string()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(UpdateError::ExtractFailed(if stderr.is_empty() {
            format!("PowerShell exited with {}", output.status)
        } else {
            stderr
        }));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn extract_portable_zip_windows(_zip_path: &Path, _dest_dir: &Path) -> Result<(), UpdateError> {
    Err(UpdateError::NoCompatibleAsset)
}

#[cfg(target_os = "windows")]
const UPDATE_DIR_PREFIX: &str = ".marktype-update-";

#[cfg(target_os = "windows")]
fn acknowledge_startup(exe: &Path, name: &str) {
    let Some(token) = name.strip_prefix(UPDATE_DIR_PREFIX) else {
        return;
    };
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return;
    }
    if let Some(parent) = exe.parent() {
        let session = parent.join(name);
        if session.join("previous.exe").is_file() {
            let _ = File::create_new(session.join("ready"));
        }
    }
}

/// Only the process that has opened its first window acknowledges a swap.
#[cfg(target_os = "windows")]
pub(super) fn confirm_update_startup() {
    if let Ok(name) = std::env::var("MARKTYPE_UPDATE_SESSION")
        && let Ok(exe) = std::env::current_exe()
    {
        acknowledge_startup(&exe, &name);
    }
}

/// Stage the portable executable on the target volume before closing the
/// running client. A copy failure can then be reported in the current window.
#[cfg(target_os = "windows")]
fn launch_helper(staged: &StagedUpdate, current_exe: &Path) -> Result<(), UpdateError> {
    let portable = staged.install_kind == InstallKind::Portable;
    let parent = if portable {
        current_exe
            .parent()
            .ok_or_else(|| UpdateError::LaunchFailed("Missing executable directory".into()))?
            .to_path_buf()
    } else {
        default_updates_dir()
    };
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session = parent.join(format!("{UPDATE_DIR_PREFIX}{pid:08x}{nanos:024x}"));
    // Exclusive creation also checks write permissions without truncating a
    // pre-existing probe or backup belonging to the user.
    fs::create_dir(&session)
        .map_err(|_| UpdateError::InstallDirNotWritable(parent.display().to_string()))?;
    let candidate = session.join("next.exe");
    let script = session.join("apply-update.ps1");
    let launch = || -> std::io::Result<()> {
        if portable {
            fs::copy(&staged.staged_path, &candidate)?;
        }
        fs::write(&script, APPLY_UPDATE_PS1)?;
        Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script)
            .arg("-OldPid")
            .arg(pid.to_string())
            .arg("-Mode")
            .arg(if portable { "portable" } else { "installer" })
            .arg("-SourcePath")
            .arg(&staged.staged_path)
            .arg("-TargetExe")
            .arg(current_exe)
            .arg("-ExpectedSha256")
            .arg(&staged.sha256)
            .spawn()?;
        Ok(())
    };
    if let Err(err) = launch() {
        let _ = fs::remove_file(&candidate);
        let _ = fs::remove_file(&script);
        let _ = fs::remove_dir(&session);
        return Err(UpdateError::LaunchFailed(err.to_string()));
    }
    Ok(())
}

/// Launch a detached helper to wait for the client, apply the update and relaunch.
pub fn launch_staged_update(staged: &StagedUpdate) -> Result<(), UpdateError> {
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe().map_err(|e| UpdateError::LaunchFailed(e.to_string()))?;
        launch_helper(staged, &exe)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = staged;
        Err(UpdateError::NoCompatibleAsset)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_check_joining_background_request_gets_a_final_state() {
        for (result, expected) in [
            (Ok(None), "current"),
            (Err(UpdateError::NoReleaseYet), "no-release"),
            (Err(UpdateError::Network("offline".into())), "error"),
        ] {
            let mut state = UpdateState::Checking { manual: false };
            assert!(state.join_check(true));
            assert!(state.finish_check(result, None, UiLanguage::En).is_none());
            let actual = match state {
                UpdateState::UpToDate { .. } => "current",
                UpdateState::NoReleaseYet => "no-release",
                UpdateState::Error { .. } => "error",
                _ => panic!("manual request did not resolve"),
            };
            assert_eq!(actual, expected);
        }
        let mut state = UpdateState::Checking { manual: false };
        state.finish_check(Ok(None), None, UiLanguage::En);
        assert!(matches!(state, UpdateState::Idle));
    }

    #[test]
    fn verify_file_sha256_computes_expected_digest() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.bin");
        fs::write(&file, b"marktype-update-test").unwrap();

        let mut hasher = Sha256::new();
        hasher.update(b"marktype-update-test");
        let expected = hex::encode(hasher.finalize());

        assert_eq!(verify_file_sha256(&file).unwrap(), expected);
    }

    #[test]
    fn cleanup_removes_expired_cache_entries_without_touching_user_backups() {
        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir.path().join("app");
        let updates_dir = dir.path().join("updates");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(updates_dir.join("0.0.9")).unwrap();
        fs::create_dir_all(updates_dir.join(CURRENT_VERSION)).unwrap();
        fs::create_dir_all(updates_dir.join("99.0.0")).unwrap();

        let exe = app_dir.join("marktype.exe");
        let bak = app_dir.join("marktype.exe.bak");
        let script = updates_dir.join("apply-update.ps1");
        fs::write(&exe, b"MZ").unwrap();
        fs::write(&bak, b"MZ").unwrap();
        fs::write(&script, b"# ps1").unwrap();

        cleanup_old_updates(&updates_dir);

        assert_eq!(fs::read(&bak).unwrap(), b"MZ");
        assert!(!script.exists());
        assert!(!updates_dir.join("0.0.9").exists());
        assert!(!updates_dir.join(CURRENT_VERSION).exists());
        assert!(updates_dir.join("99.0.0").exists());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn acknowledgement_requires_an_update_session_with_a_backup() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("marktype.exe");
        let name = format!("{UPDATE_DIR_PREFIX}{:032x}", 1);
        let dir = root.path().join(&name);
        fs::create_dir(&dir).unwrap();
        acknowledge_startup(&exe, &name);
        assert!(!dir.join("ready").exists());
        fs::write(dir.join("previous.exe"), b"old").unwrap();
        acknowledge_startup(&exe, &format!(".\\{name}"));
        assert!(!dir.join("ready").exists());
        acknowledge_startup(&exe, &name);
        assert!(dir.join("ready").is_file());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn portable_swap_preserves_adjacent_files_and_rolls_back_on_launch_failure() {
        // Exercise the actual filesystem operations, with process launch mocked.
        // Both executable fixtures are small text files in the test directory.
        let root = tempfile::tempdir().unwrap();
        let app = root.path().join("space [app]");
        fs::create_dir(&app).unwrap();
        let exe = app.join("marktype.exe");
        let readme = app.join("README.md");
        let backup = app.join("marktype.exe.bak");
        fs::write(&readme, b"user readme").unwrap();
        fs::write(&backup, b"user backup").unwrap();
        let wrapper = root.path().join("mock-launch.ps1");
        fs::write(&wrapper, r#"
function Start-Process {
    param([string]$FilePath, [switch]$PassThru)
    if ([IO.File]::ReadAllText($FilePath) -ne 'new') { throw 'Swap missing' }
    if ($env:TEST_LAUNCH -eq 'error') { throw 'Simulated launch failure' }
    if ($env:TEST_LAUNCH -eq 'ok') {
        $dir = Join-Path (Split-Path -Parent $FilePath) $env:MARKTYPE_UPDATE_SESSION
        [IO.File]::WriteAllText((Join-Path $dir 'ready'), '')
    }
    [PSCustomObject]@{ HasExited = $true }
}
& $env:TEST_SCRIPT -OldPid 2147483647 -Mode portable -SourcePath unused -TargetExe $env:TEST_EXE -ExpectedSha256 $env:TEST_SHA
exit $LASTEXITCODE
"#).unwrap();
        for (id, mode) in ["mismatch", "error", "exit", "ok"].into_iter().enumerate() {
            let session = app.join(format!("{UPDATE_DIR_PREFIX}{id:032x}"));
            fs::create_dir(&session).unwrap();
            fs::write(&exe, b"old").unwrap();
            fs::write(session.join("next.exe"), b"new").unwrap();
            let script = session.join("apply-update.ps1");
            fs::write(&script, APPLY_UPDATE_PS1).unwrap();
            let hash = if mode == "mismatch" {
                "0".repeat(64)
            } else {
                crate::storage::sha256_hex(b"new")
            };
            let output = Command::new("powershell.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&wrapper)
                .env("TEST_SCRIPT", &script)
                .env("TEST_EXE", &exe)
                .env("TEST_SHA", hash)
                .env("TEST_LAUNCH", mode)
                .output()
                .unwrap();
            let log = session.join("update-error.log");
            let detail = fs::read_to_string(&log).unwrap_or_default();
            assert_eq!(
                output.status.success(),
                mode == "ok",
                "{mode}: {detail} {}",
                String::from_utf8_lossy(&output.stderr)
            );
            if mode == "ok" {
                assert_eq!(fs::read(&exe).unwrap(), b"new");
                assert!(!session.exists());
            } else {
                assert_eq!(fs::read(&exe).unwrap(), b"old");
                let expected = if mode == "mismatch" {
                    "SHA-256"
                } else {
                    "Restored"
                };
                assert!(detail.contains(expected), "{mode}: {detail}");
            }
            assert_eq!(fs::read(&readme).unwrap(), b"user readme");
            assert_eq!(fs::read(&backup).unwrap(), b"user backup");
        }
    }

    #[test]
    fn format_bytes_and_localized_errors_render_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(4096), "4 KB");
        assert_eq!(format_bytes(15 * 1024 * 1024), "15.0 MB");

        let err = UpdateError::ChecksumMismatch {
            expected: "abcdef0123456789".into(),
            actual: "1234567890abcdef".into(),
        };
        assert!(err.localized(UiLanguage::ZhCn).contains("校验失败"));
        assert!(err.localized(UiLanguage::En).contains("checksum mismatch"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn extract_portable_zip_windows_extracts_valid_archive_in_spaced_path() {
        let root = tempfile::tempdir().unwrap();
        let spaced = root.path().join("space [dir]");
        let src_dir = spaced.join("src");
        let dest_dir = spaced.join("extracted");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();

        let exe_src = src_dir.join("marktype.exe");
        let readme_src = src_dir.join("README.md");
        fs::write(&exe_src, b"MZtest").unwrap();
        fs::write(&readme_src, b"# MarkType\n").unwrap();
        let zip_path = spaced.join("MarkType-windows-x64.zip");

        let zip_out = Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "Compress-Archive -LiteralPath @('{}', '{}') -DestinationPath '{}' -Force",
                    exe_src.to_string_lossy().replace('\'', "''"),
                    readme_src.to_string_lossy().replace('\'', "''"),
                    zip_path.to_string_lossy().replace('\'', "''")
                ),
            ])
            .output()
            .unwrap();
        assert!(
            zip_out.status.success(),
            "Compress-Archive failed: {}",
            String::from_utf8_lossy(&zip_out.stderr)
        );

        extract_portable_zip_windows(&zip_path, &dest_dir).unwrap();

        assert_eq!(fs::read(dest_dir.join("marktype.exe")).unwrap(), b"MZtest");
        assert_eq!(
            fs::read(dest_dir.join("README.md")).unwrap(),
            b"# MarkType\n"
        );
        assert!(!spaced.join("extract-update.ps1").exists());
    }

    fn spawn_test_http_server(
        expected_requests: usize,
        handler: impl Fn(&str, &str) -> String + Send + 'static,
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::io::BufRead;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let handle = std::thread::spawn(move || {
            for _ in 0..expected_requests {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                let _ = reader.read_line(&mut req_line);
                loop {
                    let mut hdr = String::new();
                    if reader.read_line(&mut hdr).unwrap_or(0) == 0 || hdr.trim().is_empty() {
                        break;
                    }
                }
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");
                let response = handler(method, path);
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        (base_url, handle)
    }

    #[test]
    fn rate_limited_api_falls_back_to_web_redirect_and_probes_assets() {
        let (base, server) = spawn_test_http_server(6, |method, path| match (method, path) {
            ("GET", "/api/latest") => concat!(
                "HTTP/1.1 403 Forbidden\r\n",
                "X-RateLimit-Remaining: 0\r\n",
                "Content-Length: 0\r\n",
                "Connection: close\r\n\r\n"
            )
            .to_owned(),
            ("GET", "/releases/latest") => format!(
                "HTTP/1.1 302 Found\r\nLocation: {base}/releases/tag/v9.9.9\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                base = ""
            ),
            ("GET", "/releases/download/v9.9.9/MarkType-windows-x64.zip") => concat!(
                "HTTP/1.1 206 Partial Content\r\n",
                "Content-Range: bytes 0-0/12345\r\n",
                "Content-Length: 1\r\n",
                "Connection: close\r\n\r\nP"
            )
            .to_owned(),
            ("GET", "/releases/download/v9.9.9/MarkType-windows-x64.zip.sha256") => concat!(
                "HTTP/1.1 403 Forbidden\r\n",
                "Content-Length: 0\r\n",
                "Connection: close\r\n\r\n"
            )
            .to_owned(),
            ("HEAD", "/releases/download/v9.9.9/MarkType-windows-x64.zip.sha256") => concat!(
                "HTTP/1.1 302 Found\r\n",
                "Location: https://objects.example.com/sha256\r\n",
                "Content-Length: 0\r\n",
                "Connection: close\r\n\r\n"
            )
            .to_owned(),
            ("GET", "/raw/v9.9.9/docs/releases/v9.9.9.md") => {
                let body = "## Fixes\n- Unified UI styling";
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            }
            other => panic!("Unexpected request: {other:?}"),
        });

        let api_url = format!("{base}/api/latest");
        let web_latest = format!("{base}/releases/latest");
        let web_base = format!("{base}/releases");
        let raw_base = format!("{base}/raw");

        let release = check_latest_release_with_endpoints(
            &api_url,
            Some(WebFallbackEndpoints {
                latest_url: &web_latest,
                base_releases_url: &web_base,
                raw_repo_base_url: &raw_base,
            }),
            InstallKind::Portable,
            true,
        )
        .unwrap()
        .expect("should detect v9.9.9 via web redirect fallback");

        server.join().unwrap();

        assert_eq!(release.version, SemVer::parse("9.9.9").unwrap());
        assert_eq!(release.html_url, format!("{base}/releases/tag/v9.9.9"));
        assert_eq!(release.notes, "## Fixes\n- Unified UI styling");
        let pkg = release.package_asset.unwrap();
        assert_eq!(pkg.size, 12345);
        assert_eq!(
            pkg.browser_download_url,
            format!("{base}/releases/download/v9.9.9/MarkType-windows-x64.zip")
        );
        assert!(release.sha256_asset.is_some());
    }

    #[test]
    fn web_fallback_loads_release_notes_asset_when_raw_endpoint_unavailable() {
        let (base_asset, server_asset) = spawn_test_http_server(6, |method, path| {
            match (method, path) {
            ("GET", "/api/latest") => {
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            }
            ("GET", "/releases/latest") => {
                "HTTP/1.1 302 Found\r\nLocation: /releases/tag/v9.9.9\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .into()
            }
            ("GET", "/releases/download/v9.9.9/MarkType-windows-x64.zip") => concat!(
                "HTTP/1.1 206 Partial Content\r\n",
                "Content-Range: bytes 0-0/54321\r\n",
                "Content-Length: 1\r\n",
                "Connection: close\r\n\r\nP"
            )
            .into(),
            ("GET", "/releases/download/v9.9.9/MarkType-windows-x64.zip.sha256")
            | ("GET", "/raw/v9.9.9/docs/releases/v9.9.9.md") => {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            }
            ("GET", "/releases/download/v9.9.9/release-notes.md") => {
                let body = "### What's Changed\n- Asset fallback notes";
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/markdown; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            }
            other => panic!("Unexpected request: {other:?}"),
        }
        });
        let release = check_latest_release_with_endpoints(
            &format!("{base_asset}/api/latest"),
            Some(WebFallbackEndpoints {
                latest_url: &format!("{base_asset}/releases/latest"),
                base_releases_url: &format!("{base_asset}/releases"),
                raw_repo_base_url: &format!("{base_asset}/raw"),
            }),
            InstallKind::Portable,
            true,
        )
        .unwrap()
        .expect("should resolve v9.9.9 with release-notes.md asset");
        server_asset.join().unwrap();
        assert_eq!(release.notes, "### What's Changed\n- Asset fallback notes");

        let (base_empty, server_empty) = spawn_test_http_server(6, |method, path| {
            match (method, path) {
            ("GET", "/api/latest") => {
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            }
            ("GET", "/releases/latest") => {
                "HTTP/1.1 302 Found\r\nLocation: /releases/tag/v9.9.9\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .into()
            }
            ("GET", "/releases/download/v9.9.9/MarkType-windows-x64.zip") => concat!(
                "HTTP/1.1 206 Partial Content\r\n",
                "Content-Range: bytes 0-0/54321\r\n",
                "Content-Length: 1\r\n",
                "Connection: close\r\n\r\nP"
            )
            .into(),
            ("GET", "/releases/download/v9.9.9/MarkType-windows-x64.zip.sha256")
            | ("GET", "/raw/v9.9.9/docs/releases/v9.9.9.md")
            | ("GET", "/releases/download/v9.9.9/release-notes.md") => {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            }
            other => panic!("Unexpected request: {other:?}"),
        }
        });
        let release_no_notes = check_latest_release_with_endpoints(
            &format!("{base_empty}/api/latest"),
            Some(WebFallbackEndpoints {
                latest_url: &format!("{base_empty}/releases/latest"),
                base_releases_url: &format!("{base_empty}/releases"),
                raw_repo_base_url: &format!("{base_empty}/raw"),
            }),
            InstallKind::Portable,
            true,
        )
        .unwrap()
        .expect("missing notes must not fail update detection");
        server_empty.join().unwrap();
        assert!(release_no_notes.notes.is_empty());
    }

    #[test]
    fn web_fallback_handles_no_release_and_up_to_date_without_head_probes() {
        let (base_none, server_none) = spawn_test_http_server(2, |method, path| {
            match (method, path) {
            ("GET", "/api/latest") => {
                "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .into()
            }
            ("GET", "/releases/latest") => {
                "HTTP/1.1 302 Found\r\nLocation: /willimt/MarkType/releases\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .into()
            }
            other => panic!("Unexpected request: {other:?}"),
        }
        });
        let err = check_latest_release_with_endpoints(
            &format!("{base_none}/api/latest"),
            Some(WebFallbackEndpoints {
                latest_url: &format!("{base_none}/releases/latest"),
                base_releases_url: &format!("{base_none}/releases"),
                raw_repo_base_url: &format!("{base_none}/raw"),
            }),
            InstallKind::Installer,
            true,
        )
        .unwrap_err();
        server_none.join().unwrap();
        assert_eq!(err, UpdateError::NoReleaseYet);

        let cur_tag = format!("v{CURRENT_VERSION}");
        let (base_same, server_same) = spawn_test_http_server(2, move |method, path| {
            match (method, path) {
                ("GET", "/api/latest") => {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .into()
                }
                ("GET", "/releases/latest") => format!(
                    "HTTP/1.1 302 Found\r\nLocation: /willimt/MarkType/releases/tag/{cur_tag}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                ),
                other => panic!("Unexpected request: {other:?}"),
            }
        });
        let same = check_latest_release_with_endpoints(
            &format!("{base_same}/api/latest"),
            Some(WebFallbackEndpoints {
                latest_url: &format!("{base_same}/releases/latest"),
                base_releases_url: &format!("{base_same}/releases"),
                raw_repo_base_url: &format!("{base_same}/raw"),
            }),
            InstallKind::Portable,
            true,
        )
        .unwrap();
        server_same.join().unwrap();
        assert_eq!(same, None);
    }
}
