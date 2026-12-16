//! Local & remote image format detection and bounded remote HTTPS cache.

use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const MAX_CACHE_BYTES: u64 = 150 * 1024 * 1024;
const MAX_MEMORY_ENTRIES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaFormat {
    Png,
    Jpeg,
    Webp,
    Gif,
    Svg,
}

impl MediaFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
            Self::Svg => "svg",
        }
    }

    #[inline]
    pub const fn ext(self) -> &'static str {
        self.extension()
    }

    pub fn sniff(bytes: &[u8], file_name: Option<&str>) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Self::Png);
        }
        if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
            return Some(Self::Jpeg);
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return Some(Self::Webp);
        }
        if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            return Some(Self::Gif);
        }
        // A short probe can end in the middle of a multibyte SVG character.
        let probe = &bytes[..bytes.len().min(512)];
        let head = match std::str::from_utf8(probe) {
            Ok(text) => Some(text),
            Err(e) if e.error_len().is_none() => {
                std::str::from_utf8(&probe[..e.valid_up_to()]).ok()
            }
            Err(_) => None,
        };
        if let Some(s) = head {
            let trimmed = s.trim_start_matches('\u{feff}').trim_start();
            if trimmed.starts_with("<svg")
                || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"))
            {
                return Some(Self::Svg);
            }
        }
        file_name.and_then(Self::from_path_str)
    }

    pub fn from_path_str(path: &str) -> Option<Self> {
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())?
            .to_ascii_lowercase();
        match ext.as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "webp" => Some(Self::Webp),
            "gif" => Some(Self::Gif),
            "svg" => Some(Self::Svg),
            _ => None,
        }
    }
}

pub fn is_image_path(path: &Path) -> bool {
    path.to_str().and_then(MediaFormat::from_path_str).is_some()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImagePayload {
    pub bytes: Vec<u8>,
    pub format: MediaFormat,
    pub alt: String,
    pub original_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteImageState {
    Idle,
    Loading,
    Ready(PathBuf),
    Failed(String),
}

#[derive(Clone)]
pub struct RemoteImageCache {
    dir: PathBuf,
    states: Arc<Mutex<HashMap<String, RemoteImageState>>>,
}

fn insert_bounded(map: &mut HashMap<String, RemoteImageState>, key: String, val: RemoteImageState) {
    if !map.contains_key(&key) && map.len() >= MAX_MEMORY_ENTRIES {
        let victims: Vec<String> = map
            .iter()
            .filter(|(_, v)| !matches!(v, RemoteImageState::Loading))
            .take(map.len() / 4 + 1)
            .map(|(k, _)| k.clone())
            .collect();
        for victim in victims {
            map.remove(&victim);
        }
    }
    map.insert(key, val);
}

impl RemoteImageCache {
    pub fn new(ephemeral: bool) -> Self {
        let dir = if ephemeral {
            std::env::temp_dir().join("marktype-preview-remote-cache")
        } else {
            default_cache_dir()
        };
        Self {
            dir,
            states: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn set_allow_remote(&self, _allow: bool) {}

    pub fn state(&self, url: &str) -> RemoteImageState {
        let guard = match self.states.lock() {
            Ok(g) => g,
            Err(_) => return RemoteImageState::Idle,
        };
        if let Some(st) = guard.get(url) {
            return st.clone();
        }
        drop(guard);

        if let Some(hit) = self.find_on_disk(url) {
            if let Ok(mut g) = self.states.lock() {
                insert_bounded(&mut g, url.to_owned(), RemoteImageState::Ready(hit.clone()));
            }
            return RemoteImageState::Ready(hit);
        }
        RemoteImageState::Idle
    }

    pub fn begin_fetch(&self, url: &str, force_retry: bool) -> bool {
        if !is_allowed_remote_url(url) {
            return false;
        }
        let Ok(mut g) = self.states.lock() else {
            return false;
        };
        match g.get(url) {
            Some(RemoteImageState::Loading) | Some(RemoteImageState::Ready(_)) => false,
            Some(RemoteImageState::Failed(_)) if !force_retry => false,
            _ => {
                insert_bounded(&mut g, url.to_owned(), RemoteImageState::Loading);
                true
            }
        }
    }

    pub fn fetch_blocking(&self, url: &str) -> RemoteImageState {
        let result = self.download_to_disk(url);
        let next = match result {
            Ok(path) => RemoteImageState::Ready(path),
            Err(err) => RemoteImageState::Failed(err),
        };
        if let Ok(mut g) = self.states.lock() {
            insert_bounded(&mut g, url.to_owned(), next.clone());
        }
        next
    }

    /// Reuse the bytes of a successful PUT for the editor preview. This must
    /// neither enable external downloads nor turn a cache miss into a failed PUT.
    pub(super) fn remember_upload(&self, url: &str, image: &ImagePayload) {
        if is_allowed_remote_url(url)
            && image.bytes.len() <= MAX_IMAGE_BYTES
            && let Ok(path) = self.store(url, image.format, &image.bytes)
            && let Ok(mut states) = self.states.lock()
        {
            insert_bounded(&mut states, url.to_owned(), RemoteImageState::Ready(path));
        }
    }

    fn download_to_disk(&self, url: &str) -> Result<PathBuf, String> {
        let parsed = remote_image_address(url)?;
        if let Some(existing) = self.find_on_disk(url) {
            return Ok(existing);
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .timeout_connect(Some(std::time::Duration::from_secs(8)))
            .https_only(true)
            .http_status_as_error(false)
            .max_redirects(5)
            .build()
            .into();

        let mut resp = agent
            .get(parsed.as_str())
            .call()
            .map_err(|_| "Could not reach image server.")?;

        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("HTTP {status}"));
        }

        let bytes = resp
            .body_mut()
            .with_config()
            .limit(MAX_IMAGE_BYTES as u64)
            .read_to_vec()
            .map_err(|_| "Download failed or exceeds 20 MiB.")?;
        let format =
            MediaFormat::sniff(&bytes, None).ok_or("Server did not return a supported image.")?;
        self.store(url, format, &bytes)
    }

    fn store(&self, url: &str, format: MediaFormat, bytes: &[u8]) -> Result<PathBuf, String> {
        let key = url_hash(url);
        let final_path = self.dir.join(format!("{key}.{}", format.extension()));
        crate::storage::write_atomic_bytes(&final_path, bytes)
            .map_err(|e| format!("Failed to persist cached image: {e}"))?;
        let pruned = prune_cache_dir(&self.dir, MAX_CACHE_BYTES);
        if !pruned.is_empty()
            && let Ok(mut g) = self.states.lock()
        {
            g.retain(|_, st| match st {
                RemoteImageState::Ready(p) => !pruned.iter().any(|del| del == p),
                _ => true,
            });
        }
        Ok(final_path)
    }

    fn find_on_disk(&self, url: &str) -> Option<PathBuf> {
        let key = url_hash(url);
        for ext in ["png", "jpg", "webp", "gif", "svg"] {
            let p = self.dir.join(format!("{key}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }
}

pub fn is_allowed_remote_url(url: &str) -> bool {
    url.starts_with("https://")
}

// Do not echo a private query or password in an image-load diagnostic.
fn remote_image_address(url: &str) -> Result<url::Url, &'static str> {
    url::Url::parse(url)
        .ok()
        .filter(|address| {
            is_allowed_remote_url(url)
                && address.scheme() == "https"
                && address.has_host()
                && address.username().is_empty()
                && address.password().is_none()
        })
        .ok_or("Use an HTTPS image URL without credentials.")
}

fn url_hash(url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    hex::encode(hasher.finalize())[..24].to_owned()
}

fn default_cache_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|p| p.join("Library/Caches/MarkType/remote-images"));
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("MarkType/remote-images"));
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|p| p.join(".cache"))
        })
        .map(|p| p.join("marktype/remote-images"));

    base.unwrap_or_else(|| std::env::temp_dir().join("marktype-remote-images"))
}

fn prune_cache_dir(dir: &PathBuf, max_bytes: u64) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_image_path(&path) {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            let size = meta.len();
            total = total.saturating_add(size);
            let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            files.push((path, size, mtime));
        }
    }
    if total <= max_bytes {
        return Vec::new();
    }
    files.sort_by_key(|(_, _, t)| *t);
    let mut removed = Vec::new();
    for (path, size, _) in files {
        if total <= max_bytes * 4 / 5 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
            removed.push(path);
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_preview_rejects_unsafe_addresses_before_connecting_and_redacts_secrets() {
        for address in [
            "http://img.example/picture.png?token=sample",
            "file:///tmp/picture.png",
            "https://test:sample@host.example/a",
            "https://sample@host.example/a",
            "https://",
        ] {
            let msg = remote_image_address(address).unwrap_err();
            assert_eq!(msg, "Use an HTTPS image URL without credentials.");
            assert!(!msg.contains("sample"));
        }
    }

    #[test]
    fn upload_preview_reuses_the_local_payload_without_fetching_other_links() {
        let dir = tempfile::tempdir().unwrap();
        let cache = RemoteImageCache {
            dir: dir.path().join("cache"),
            states: Default::default(),
        };
        let url = "https://img.example/photos/1.png";
        let payload = ImagePayload {
            bytes: b"\x89PNG\r\n\x1a\n".to_vec(),
            format: MediaFormat::Png,
            alt: String::new(),
            original_name: None,
        };
        cache.remember_upload(url, &payload);
        let RemoteImageState::Ready(path) = cache.state(url) else {
            panic!("missing uploaded preview")
        };
        assert_eq!(std::fs::read(&path).unwrap(), payload.bytes);
        assert!(!cache.begin_fetch(url, false));
        assert_eq!(
            cache.state("https://img.example/another.png"),
            RemoteImageState::Idle
        );
        cache.states.lock().unwrap().clear();
        assert_eq!(cache.state(url), RemoteImageState::Ready(path));
    }

    #[test]
    fn svg_header_can_end_mid_character() {
        let svg = format!("<svg> {}</svg>", "中".repeat(200));
        assert_eq!(
            MediaFormat::sniff(svg.as_bytes(), None),
            Some(MediaFormat::Svg)
        );
    }
}
