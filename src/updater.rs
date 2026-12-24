//! Headless online-update core: SemVer parsing, GitHub Releases metadata
//! parsing, install-mode detection, SHA-256 manifest parsing, and URL guards.

use serde::Deserialize;
use std::cmp::Ordering;
use std::fmt;
#[cfg(test)]
use std::fs;
use std::path::Path;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "willimt/MarkType";
pub const DEFAULT_RELEASES_API_URL: &str =
    "https://api.github.com/repos/willimt/MarkType/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/willimt/MarkType/releases";
pub const RELEASES_LATEST_WEB_URL: &str = "https://github.com/willimt/MarkType/releases/latest";
pub const RAW_GITHUB_REPO_BASE_URL: &str = "https://raw.githubusercontent.com/willimt/MarkType";
pub const RELEASE_NOTES_ASSET_NAME: &str = "release-notes.md";
pub const INSTALLER_ASSET_NAME: &str = "MarkType-windows-x64-setup.exe";
pub const INSTALLER_SHA_ASSET_NAME: &str = "MarkType-windows-x64-setup.exe.sha256";
pub const PORTABLE_ASSET_NAME: &str = "MarkType-windows-x64.zip";
pub const PORTABLE_SHA_ASSET_NAME: &str = "MarkType-windows-x64.zip.sha256";
pub const AUTO_CHECK_INTERVAL_SECS: u64 = 12 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreId {
    Numeric(u64),
    AlphaNum(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::AlphaNum(_)) => Ordering::Less,
            (Self::AlphaNum(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNum(a), Self::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for PreId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Numeric(n) => write!(f, "{n}"),
            Self::AlphaNum(s) => f.write_str(s),
        }
    }
}

/// Semantic version parsed per SemVer 2.0.0 (`major.minor.patch[-pre.release]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<PreId>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let core_and_pre = without_v.split('+').next()?;
        let (core, pre_str) = match core_and_pre.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (core_and_pre, None),
        };

        let mut nums = core.split('.');
        let major = parse_numeric_part(nums.next()?)?;
        let minor = parse_numeric_part(nums.next()?)?;
        let patch = parse_numeric_part(nums.next()?)?;
        if nums.next().is_some() {
            return None;
        }

        let mut pre = Vec::new();
        if let Some(p) = pre_str {
            if p.is_empty() {
                return None;
            }
            for seg in p.split('.') {
                if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                    return None;
                }
                if seg.bytes().all(|b| b.is_ascii_digit()) {
                    pre.push(PreId::Numeric(parse_numeric_part(seg)?));
                } else {
                    pre.push(PreId::AlphaNum(seg.to_owned()));
                }
            }
        }

        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse::<u64>().ok()
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            Ordering::Equal => {}
            non_eq => return non_eq,
        }
        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                    match a.cmp(b) {
                        Ordering::Equal => continue,
                        non_eq => return non_eq,
                    }
                }
                self.pre.len().cmp(&other.pre.len())
            }
        }
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            f.write_str("-")?;
            for (idx, id) in self.pre.iter().enumerate() {
                if idx > 0 {
                    f.write_str(".")?;
                }
                write!(f, "{id}")?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InstallKind {
    Installer,
    #[default]
    Portable,
}

impl InstallKind {
    /// Only the executable registered for this installation uses installer updates.
    pub fn detect_install_kind(exe_path: &Path) -> Self {
        #[cfg(all(windows, feature = "desktop"))]
        let registered = marktype_win::installation::registered_install_dir();
        #[cfg(not(all(windows, feature = "desktop")))]
        let registered: Option<std::path::PathBuf> = None;
        Self::from_registration(exe_path, registered.as_deref())
    }

    fn from_registration(exe_path: &Path, registered_dir: Option<&Path>) -> Self {
        let Some(dir) = registered_dir else {
            return Self::Portable;
        };
        if let (Ok(running), Ok(installed)) = (
            exe_path.canonicalize(),
            dir.join("marktype.exe").canonicalize(),
        ) && crate::preferences::same_workspace_path(&running, &installed)
        {
            return Self::Installer;
        }
        Self::Portable
    }

    pub fn expected_asset_names(self) -> (&'static str, &'static str) {
        match self {
            Self::Installer => (INSTALLER_ASSET_NAME, INSTALLER_SHA_ASSET_NAME),
            Self::Portable => (PORTABLE_ASSET_NAME, PORTABLE_SHA_ASSET_NAME),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: SemVer,
    pub title: String,
    pub notes: String,
    pub html_url: String,
    pub published_at: Option<String>,
    pub install_kind: InstallKind,
    pub package_asset: Option<ReleaseAsset>,
    pub sha256_asset: Option<ReleaseAsset>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawGitHubAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawGitHubRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: Option<String>,
    published_at: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<RawGitHubAsset>,
}

/// Parse a GitHub Releases API JSON payload and select the matching package & SHA-256 assets.
pub fn parse_github_release(json: &str, install_kind: InstallKind) -> Result<ReleaseInfo, String> {
    let raw: RawGitHubRelease =
        serde_json::from_str(json).map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
    if raw.draft {
        return Err("Release is a draft".into());
    }
    let version = SemVer::parse(&raw.tag_name)
        .ok_or_else(|| format!("Invalid release tag version: {}", raw.tag_name))?;
    if raw.prerelease || !version.pre.is_empty() {
        return Err("Release is a prerelease".into());
    }

    let (pkg_name, sha_name) = install_kind.expected_asset_names();
    let package_asset = raw
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(pkg_name))
        .map(|a| ReleaseAsset {
            name: a.name.clone(),
            browser_download_url: a.browser_download_url.clone(),
            size: a.size,
        });
    let sha256_asset = raw
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(sha_name))
        .map(|a| ReleaseAsset {
            name: a.name.clone(),
            browser_download_url: a.browser_download_url.clone(),
            size: a.size,
        });

    let raw_html_url = raw.html_url.as_deref().unwrap_or("");
    let html_url = if is_allowed_update_url(raw_html_url, false) {
        raw_html_url.to_owned()
    } else {
        RELEASES_PAGE_URL.to_owned()
    };
    let raw_name = raw.name.as_deref().unwrap_or("").trim();
    let title = if raw_name.is_empty() {
        format!("MarkType v{version}")
    } else {
        raw_name.to_owned()
    };
    let notes = raw.body.as_deref().unwrap_or("").trim().to_owned();
    let published_at = raw
        .published_at
        .as_deref()
        .map(str::trim)
        .and_then(|s| s.get(..10))
        .map(str::to_owned);

    Ok(ReleaseInfo {
        tag_name: raw.tag_name,
        version,
        title,
        notes,
        html_url,
        published_at,
        install_kind,
        package_asset,
        sha256_asset,
    })
}

/// Extract a release tag from a `github.com/<owner>/<repo>/releases/latest` redirect `Location`.
/// Returns `Ok(None)` when GitHub redirects back to `/releases` (no published stable release yet).
pub fn parse_release_tag_from_redirect(location: &str) -> Result<Option<String>, String> {
    let trimmed = location.trim();
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    let clean = without_query.trim_end_matches('/');

    if let Some((_, after_tag)) = clean.split_once("/releases/tag/") {
        let lower = after_tag.to_ascii_lowercase();
        if after_tag.is_empty()
            || after_tag.contains('/')
            || after_tag.contains('\\')
            || after_tag.contains("..")
            || after_tag
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || lower.contains("%2f")
            || lower.contains("%5c")
        {
            return Err(format!("Invalid release tag in redirect: {location}"));
        }
        return Ok(Some(after_tag.to_owned()));
    }
    if clean.ends_with("/releases") {
        return Ok(None);
    }
    Err(format!("Unexpected release redirect location: {location}"))
}

/// Trim fallback release notes and discard HTML error or captive-portal pages.
pub fn sanitize_fallback_release_notes(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let head = &trimmed[..trimmed.floor_char_boundary(32)];
    let lower = head.to_ascii_lowercase();
    if lower.starts_with("<!doctype") || lower.starts_with("<html") {
        return String::new();
    }
    trimmed.to_owned()
}

/// Construct deterministic GitHub Release asset metadata when falling back to web redirect resolution.
pub fn build_fallback_release_info(
    tag_name: &str,
    install_kind: InstallKind,
    base_releases_url: &str,
    pkg_size: Option<u64>,
    sha_exists: bool,
    notes: &str,
    allow_localhost: bool,
) -> Result<ReleaseInfo, String> {
    let version = SemVer::parse(tag_name)
        .ok_or_else(|| format!("Invalid release tag version: {tag_name}"))?;
    if !version.pre.is_empty() {
        return Err("Release is a prerelease".into());
    }

    let base = base_releases_url.trim_end_matches('/');
    let tag_url = format!("{base}/tag/{tag_name}");
    let html_url = if is_allowed_update_url(&tag_url, allow_localhost) {
        tag_url
    } else {
        RELEASES_PAGE_URL.to_owned()
    };

    let (pkg_name, sha_name) = install_kind.expected_asset_names();
    let package_asset = pkg_size.map(|size| ReleaseAsset {
        name: pkg_name.to_owned(),
        browser_download_url: format!("{base}/download/{tag_name}/{pkg_name}"),
        size,
    });
    let sha256_asset = sha_exists.then(|| ReleaseAsset {
        name: sha_name.to_owned(),
        browser_download_url: format!("{base}/download/{tag_name}/{sha_name}"),
        size: 0,
    });

    Ok(ReleaseInfo {
        tag_name: tag_name.to_owned(),
        version: version.clone(),
        title: format!("MarkType v{version}"),
        notes: sanitize_fallback_release_notes(notes),
        html_url,
        published_at: None,
        install_kind,
        package_asset,
        sha256_asset,
    })
}

/// Extract total byte length from an HTTP `Content-Range` header (e.g. `bytes 0-0/12345`).
pub fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, total_part) = header.trim().rsplit_once('/')?;
    let total = total_part.trim();
    if total == "*" {
        return None;
    }
    total.parse::<u64>().ok()
}

/// Extract a 64-char lowercase SHA-256 hex digest from a `.sha256` manifest.
pub fn parse_sha256_manifest(raw: &str, expected_filename: &str) -> Option<String> {
    let expected_base = Path::new(expected_filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(expected_filename);

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        match parts.next() {
            None => return Some(hash.to_ascii_lowercase()),
            Some(rest) => {
                let file_col = rest.trim().trim_start_matches('*');
                if file_col.is_empty() {
                    return Some(hash.to_ascii_lowercase());
                }
                let file_base = Path::new(file_col)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(file_col);
                if file_col.eq_ignore_ascii_case(expected_filename)
                    || file_base.eq_ignore_ascii_case(expected_base)
                {
                    return Some(hash.to_ascii_lowercase());
                }
            }
        }
    }
    None
}

pub fn is_update_available(current_str: &str, candidate: &SemVer) -> bool {
    let Some(current) = SemVer::parse(current_str) else {
        return false;
    };
    candidate > &current
}

pub fn should_auto_check(auto_enabled: bool, last_check_epoch: u64, now_epoch: u64) -> bool {
    auto_enabled
        && (last_check_epoch == 0
            || now_epoch.saturating_sub(last_check_epoch) >= AUTO_CHECK_INTERVAL_SECS)
}

pub fn is_allowed_update_url(raw: &str, allow_localhost_http: bool) -> bool {
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    if let Some(rest) = raw.strip_prefix("https://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        return !authority.is_empty() && !authority.contains('@');
    }
    if allow_localhost_http && let Some(rest) = raw.strip_prefix("http://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') {
            return false;
        }
        return authority == "127.0.0.1"
            || authority == "localhost"
            || authority
                .strip_prefix("127.0.0.1:")
                .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            || authority
                .strip_prefix("localhost:")
                .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    }
    false
}

pub fn sanitize_version_dir_name(version: &str) -> String {
    let cleaned: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "unknown".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_precedence() {
        let v010 = SemVer::parse("0.1.0").unwrap();
        let v010_v = SemVer::parse("v0.1.0+build.12").unwrap();
        assert_eq!(v010, v010_v);
        assert_eq!(v010.to_string(), "0.1.0");

        let rc1 = SemVer::parse("v0.2.0-rc.1").unwrap();
        let rc2 = SemVer::parse("v0.2.0-rc.2").unwrap();
        let rc_alpha = SemVer::parse("v0.2.0-rc.beta").unwrap();
        let v020 = SemVer::parse("0.2.0").unwrap();
        let v0100 = SemVer::parse("0.10.0").unwrap();

        assert!(v010 < rc1);
        assert!(rc1 < rc2);
        assert!(rc2 < rc_alpha);
        assert!(rc_alpha < v020);
        assert!(v020 < v0100);

        assert!(SemVer::parse("01.0.0").is_none());
        assert!(SemVer::parse("1.2").is_none());
        assert!(SemVer::parse("1.2.3-").is_none());
        assert!(SemVer::parse("1.2.3-a..b").is_none());
        assert!(SemVer::parse("v1.2.3.4").is_none());
    }

    #[test]
    fn detect_install_kind_distinguishes_installer_and_portable() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("marktype.exe");
        fs::write(&exe, b"MZ").unwrap();
        assert_eq!(
            InstallKind::detect_install_kind(&exe),
            InstallKind::Portable
        );

        for name in ["uninstall.exe", "unins000.exe", "unins000.dat"] {
            fs::write(dir.path().join(name), b"MZ").unwrap();
        }
        assert_eq!(
            InstallKind::detect_install_kind(&exe),
            InstallKind::Portable
        );
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("marktype.exe"), b"MZ").unwrap();
        assert_eq!(
            InstallKind::from_registration(&exe, Some(other.path())),
            InstallKind::Portable
        );
        assert_eq!(
            InstallKind::from_registration(&exe, Some(dir.path())),
            InstallKind::Installer
        );
    }

    #[test]
    fn parse_github_release_selects_matching_assets_and_rejects_draft_prerelease() {
        let sample_json = r###"{
            "tag_name": "v0.2.0",
            "name": "MarkType v0.2.0",
            "body": "## Highlights\n- Online auto-update",
            "html_url": "https://github.com/willimt/MarkType/releases/tag/v0.2.0",
            "published_at": "2026-12-14T08:00:00Z",
            "draft": false,
            "prerelease": false,
            "assets": [
                {
                    "name": "MarkType-windows-x64.zip",
                    "browser_download_url": "https://github.com/willimt/MarkType/releases/download/v0.2.0/MarkType-windows-x64.zip",
                    "size": 12345678
                },
                {
                    "name": "MarkType-windows-x64.zip.sha256",
                    "browser_download_url": "https://github.com/willimt/MarkType/releases/download/v0.2.0/MarkType-windows-x64.zip.sha256",
                    "size": 90
                },
                {
                    "name": "MarkType-windows-x64-setup.exe",
                    "browser_download_url": "https://github.com/willimt/MarkType/releases/download/v0.2.0/MarkType-windows-x64-setup.exe",
                    "size": 11111111
                },
                {
                    "name": "MarkType-windows-x64-setup.exe.sha256",
                    "browser_download_url": "https://github.com/willimt/MarkType/releases/download/v0.2.0/MarkType-windows-x64-setup.exe.sha256",
                    "size": 96
                }
            ]
        }"###;

        let inst = parse_github_release(sample_json, InstallKind::Installer).unwrap();
        assert_eq!(inst.version, SemVer::parse("0.2.0").unwrap());
        assert_eq!(inst.published_at.as_deref(), Some("2026-12-14"));
        assert_eq!(
            inst.package_asset.as_ref().unwrap().name,
            INSTALLER_ASSET_NAME
        );
        assert_eq!(
            inst.sha256_asset.as_ref().unwrap().name,
            INSTALLER_SHA_ASSET_NAME
        );

        let port = parse_github_release(sample_json, InstallKind::Portable).unwrap();
        assert_eq!(
            port.package_asset.as_ref().unwrap().name,
            PORTABLE_ASSET_NAME
        );
        assert_eq!(
            port.sha256_asset.as_ref().unwrap().name,
            PORTABLE_SHA_ASSET_NAME
        );

        let draft_json = sample_json.replace("\"draft\": false", "\"draft\": true");
        assert!(parse_github_release(&draft_json, InstallKind::Portable).is_err());

        let pre_json = sample_json.replace("\"prerelease\": false", "\"prerelease\": true");
        assert!(parse_github_release(&pre_json, InstallKind::Portable).is_err());
        let unmarked_pre = sample_json.replace("v0.2.0", "v0.2.0-rc.1");
        assert!(parse_github_release(&unmarked_pre, InstallKind::Portable).is_err());

        let null_fields_json = r#"{
            "tag_name": "v0.2.1",
            "name": null,
            "body": null,
            "html_url": null,
            "published_at": null,
            "draft": false,
            "prerelease": false,
            "assets": []
        }"#;
        let parsed_null = parse_github_release(null_fields_json, InstallKind::Portable).unwrap();
        assert_eq!(parsed_null.title, "MarkType v0.2.1");
        assert_eq!(parsed_null.notes, "");
        assert_eq!(parsed_null.html_url, RELEASES_PAGE_URL);
        assert_eq!(parsed_null.published_at, None);
    }

    #[test]
    fn parse_sha256_manifest_handles_gnu_bsd_and_bare_formats() {
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789ABCDEF";
        let lower = digest.to_ascii_lowercase();

        assert_eq!(
            parse_sha256_manifest(
                &format!("{digest}  MarkType-windows-x64.zip\n"),
                PORTABLE_ASSET_NAME
            ),
            Some(lower.clone())
        );
        assert_eq!(
            parse_sha256_manifest(
                &format!("{digest} *dist\\MarkType-windows-x64-setup.exe\n"),
                INSTALLER_ASSET_NAME
            ),
            Some(lower.clone())
        );
        assert_eq!(
            parse_sha256_manifest(&format!("  {digest}  "), PORTABLE_ASSET_NAME),
            Some(lower)
        );
        assert_eq!(
            parse_sha256_manifest("not-a-hash  MarkType-windows-x64.zip", PORTABLE_ASSET_NAME),
            None
        );
        assert_eq!(
            parse_sha256_manifest(&format!("{digest}  other-file.zip"), PORTABLE_ASSET_NAME),
            None
        );
    }

    #[test]
    fn update_comparison_interval_and_url_guards() {
        let v020 = SemVer::parse("0.2.0").unwrap();
        let v010 = SemVer::parse("0.1.0").unwrap();
        assert!(is_update_available("0.1.0", &v020));
        assert!(!is_update_available("0.1.0", &v010));
        assert!(!is_update_available("0.2.0", &v010));

        assert!(should_auto_check(true, 0, 1000));
        assert!(!should_auto_check(false, 0, 1000));
        assert!(!should_auto_check(
            true,
            1000,
            1000 + AUTO_CHECK_INTERVAL_SECS - 1
        ));
        assert!(should_auto_check(
            true,
            1000,
            1000 + AUTO_CHECK_INTERVAL_SECS
        ));

        assert!(is_allowed_update_url(
            "https://api.github.com/repos/willimt/MarkType/releases/latest",
            false
        ));
        assert!(!is_allowed_update_url("http://example.com/a.zip", false));
        assert!(!is_allowed_update_url(
            "http://127.0.0.1:8080/latest.json",
            false
        ));
        assert!(is_allowed_update_url(
            "http://127.0.0.1:8080/latest.json",
            true
        ));
        assert!(is_allowed_update_url(
            "http://localhost:8080/latest.json",
            true
        ));
        assert!(!is_allowed_update_url("http://evil.com/latest.json", true));
        assert!(!is_allowed_update_url(
            "http://localhost:8080@evil.com/x",
            true
        ));
        assert!(!is_allowed_update_url("https://", false));
        assert!(!is_allowed_update_url("https://user@host/x", false));
        assert!(is_allowed_update_url("http://127.0.0.1/latest.json", true));
        assert!(is_allowed_update_url("http://localhost/latest.json", true));

        assert_eq!(sanitize_version_dir_name("0.2.0-rc.1"), "0.2.0-rc.1");
        assert_eq!(sanitize_version_dir_name("../bad/ver"), ".._bad_ver");
        assert_eq!(sanitize_version_dir_name(".."), "unknown");
    }

    #[test]
    fn parse_release_tag_from_redirect_handles_tags_empty_and_bad_paths() {
        assert_eq!(
            parse_release_tag_from_redirect(
                "https://github.com/willimt/MarkType/releases/tag/v0.2.0"
            ),
            Ok(Some("v0.2.0".into()))
        );
        assert_eq!(
            parse_release_tag_from_redirect("/willimt/MarkType/releases/tag/v0.2.1/?tab=1#top"),
            Ok(Some("v0.2.1".into()))
        );
        assert_eq!(
            parse_release_tag_from_redirect("https://github.com/willimt/MarkType/releases"),
            Ok(None)
        );
        assert!(
            parse_release_tag_from_redirect(
                "https://github.com/willimt/MarkType/releases/tag/v0.2.0/extra"
            )
            .is_err()
        );
        assert!(
            parse_release_tag_from_redirect(
                "https://github.com/willimt/MarkType/releases/tag/v0.2.0%2F..%2Fevil"
            )
            .is_err()
        );
        assert!(parse_release_tag_from_redirect("https://github.com/willimt/MarkType").is_err());
    }

    #[test]
    fn build_fallback_release_info_constructs_urls_and_rejects_prerelease() {
        let info = build_fallback_release_info(
            "v0.3.0",
            InstallKind::Portable,
            RELEASES_PAGE_URL,
            Some(42_000),
            true,
            "  ## Highlights\n- Feature A  \n",
            false,
        )
        .unwrap();
        assert_eq!(info.version, SemVer::parse("0.3.0").unwrap());
        assert_eq!(info.title, "MarkType v0.3.0");
        assert_eq!(info.notes, "## Highlights\n- Feature A");
        assert_eq!(
            info.html_url,
            "https://github.com/willimt/MarkType/releases/tag/v0.3.0"
        );
        assert_eq!(
            info.package_asset.as_ref().map(|a| (
                a.name.as_str(),
                a.browser_download_url.as_str(),
                a.size
            )),
            Some((
                PORTABLE_ASSET_NAME,
                "https://github.com/willimt/MarkType/releases/download/v0.3.0/MarkType-windows-x64.zip",
                42_000
            ))
        );
        assert_eq!(
            info.sha256_asset
                .as_ref()
                .map(|a| (a.name.as_str(), a.browser_download_url.as_str())),
            Some((
                PORTABLE_SHA_ASSET_NAME,
                "https://github.com/willimt/MarkType/releases/download/v0.3.0/MarkType-windows-x64.zip.sha256",
            ))
        );

        let installer = build_fallback_release_info(
            "v0.3.0",
            InstallKind::Installer,
            RELEASES_PAGE_URL,
            None,
            false,
            "<!DOCTYPE html><html>Error</html>",
            false,
        )
        .unwrap();
        assert!(installer.package_asset.is_none());
        assert!(installer.sha256_asset.is_none());
        assert!(installer.notes.is_empty());

        assert!(
            build_fallback_release_info(
                "v0.3.0-rc.1",
                InstallKind::Portable,
                RELEASES_PAGE_URL,
                Some(10),
                true,
                "",
                false,
            )
            .is_err()
        );
    }

    #[test]
    fn parse_content_range_total_extracts_known_totals() {
        assert_eq!(parse_content_range_total("bytes 0-0/12345"), Some(12345));
        assert_eq!(parse_content_range_total("bytes */0"), Some(0));
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
        assert_eq!(parse_content_range_total("invalid"), None);
    }
}
