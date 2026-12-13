//! Bounded, versioned crash recovery checkpoints and session persistence.
//!
//! Recovery journals live exclusively under the app config directory and never
//! mutate user `.md` files on disk.

use crate::storage::write_atomic_file;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const SESSION_VERSION: u32 = 1;
pub const MAX_RECOVERY_DOCS: usize = 100;
pub const MAX_RECENT_PATHS: usize = 20;
pub const MAX_RECOVERY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoveryDoc {
    pub id: usize,
    pub title: String,
    pub path: Option<PathBuf>,
    pub content: String,
    pub saved_sha256: Option<String>,
    pub dirty: bool,
    pub line_ending_crlf: bool,
    pub cursor_byte: usize,
    pub scroll_y_bits: u32,
    pub view_mode: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoveryJournal {
    pub version: u32,
    pub generation: u64,
    pub active_tab: usize,
    pub folder_root: Option<PathBuf>,
    pub recent_paths: Vec<PathBuf>,
    pub docs: Vec<RecoveryDoc>,
}

impl Default for RecoveryJournal {
    fn default() -> Self {
        Self {
            version: SESSION_VERSION,
            generation: 0,
            active_tab: 0,
            folder_root: None,
            recent_paths: Vec::new(),
            docs: Vec::new(),
        }
    }
}

pub fn default_app_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("MarkType");
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("marktype");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        return PathBuf::from(home).join(".marktype");
    }
    PathBuf::from(".marktype")
}

pub fn recovery_journal_path(base_dir: &Path) -> PathBuf {
    base_dir.join("recovery").join("session.json")
}

pub fn load_recovery_journal(base_dir: &Path) -> Result<Option<RecoveryJournal>, String> {
    let path = recovery_journal_path(base_dir);
    if !path.exists() {
        return Ok(None);
    }
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() as usize > MAX_RECOVERY_BYTES {
        return Err("Recovery journal exceeds 64 MiB safety limit".into());
    }
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let journal: RecoveryJournal =
        serde_json::from_str(&raw).map_err(|e| format!("Corrupt recovery journal: {e}"))?;
    if journal.version != SESSION_VERSION {
        return Err(format!(
            "Unsupported recovery journal version: {}",
            journal.version
        ));
    }
    Ok(Some(journal))
}

/// Ordered writer ensuring stale async checkpoints never overwrite newer generations.
#[derive(Debug)]
pub struct OrderedSessionWriter {
    base_dir: PathBuf,
    latest_committed_gen: Mutex<u64>,
}

impl OrderedSessionWriter {
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            latest_committed_gen: Mutex::new(0),
        }
    }

    pub fn write_if_newer(&self, mut journal: RecoveryJournal) -> Result<bool, String> {
        let mut guard = self
            .latest_committed_gen
            .lock()
            .map_err(|_| "Session writer lock poisoned".to_string())?;
        if journal.generation <= *guard {
            return Ok(false);
        }

        // Enforce strict bounds before serialization
        journal.version = SESSION_VERSION;
        if journal.recent_paths.len() > MAX_RECENT_PATHS {
            journal.recent_paths.truncate(MAX_RECENT_PATHS);
        }
        if journal.docs.len() > MAX_RECOVERY_DOCS {
            journal.docs.truncate(MAX_RECOVERY_DOCS);
        }

        let mut total_bytes: usize = journal.docs.iter().map(|d| d.content.len()).sum();
        while total_bytes > MAX_RECOVERY_BYTES && !journal.docs.is_empty() {
            if let Some(idx) = journal.docs.iter().rposition(|d| !d.dirty) {
                total_bytes = total_bytes.saturating_sub(journal.docs[idx].content.len());
                journal.docs.remove(idx);
            } else if let Some(popped) = journal.docs.pop() {
                total_bytes = total_bytes.saturating_sub(popped.content.len());
            }
        }

        let json = serde_json::to_vec_pretty(&journal).map_err(|e| e.to_string())?;
        if json.len() > MAX_RECOVERY_BYTES {
            return Err("Serialized recovery journal exceeds 64 MiB limit".into());
        }

        let path = recovery_journal_path(&self.base_dir);
        write_atomic_file(&path, &json).map_err(|e| e.to_string())?;
        *guard = journal.generation;
        Ok(true)
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut guard = self
            .latest_committed_gen
            .lock()
            .map_err(|_| "Session lock poisoned".to_string())?;
        *guard = u64::MAX;
        let path = recovery_journal_path(&self.base_dir);
        if path.exists() {
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_writer_rejects_stale_generations() {
        let dir = tempfile::tempdir().unwrap();
        let writer = OrderedSessionWriter::new(dir.path().to_path_buf());

        let newer = RecoveryJournal {
            generation: 5,
            active_tab: 0,
            docs: vec![RecoveryDoc {
                title: "newer".into(),
                content: "latest text".into(),
                dirty: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(writer.write_if_newer(newer).unwrap());

        let stale = RecoveryJournal {
            generation: 3,
            active_tab: 0,
            docs: vec![RecoveryDoc {
                title: "stale".into(),
                content: "old text".into(),
                dirty: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!writer.write_if_newer(stale).unwrap());

        let loaded = load_recovery_journal(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.generation, 5);
        assert_eq!(loaded.docs[0].content, "latest text");
    }

    #[test]
    fn unknown_journal_version_returns_error_without_wiping_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = recovery_journal_path(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"version": 999, "generation": 1}"#).unwrap();
        let err = load_recovery_journal(dir.path()).unwrap_err();
        assert!(err.contains("999"));
        assert!(path.exists());
    }

    #[test]
    fn clear_seals_writer_against_stale_queued_writes() {
        let dir = tempfile::tempdir().unwrap();
        let writer = OrderedSessionWriter::new(dir.path().to_path_buf());
        writer.clear().unwrap();
        let late = RecoveryJournal {
            generation: 10,
            active_tab: 0,
            docs: vec![RecoveryDoc {
                title: "late".into(),
                content: "should not appear".into(),
                dirty: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!writer.write_if_newer(late).unwrap());
        assert!(!recovery_journal_path(dir.path()).exists());
    }
}
