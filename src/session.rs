//! Bounded, versioned crash recovery checkpoints and session persistence.
//!
//! Recovery journals live exclusively under the app config directory and never
//! mutate user `.md` files on disk.

use crate::storage::write_atomic_bytes;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const SESSION_VERSION: u32 = 1;
pub const MAX_RECOVERY_DOCS: usize = 100;
pub const MAX_RECENT_PATHS: usize = 20;
pub const MAX_RECOVERY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryDoc {
    #[serde(default)]
    pub id: usize,
    #[serde(default)]
    pub title: String,
    pub path: Option<PathBuf>,
    pub content: String,
    pub saved_sha256: Option<String>,
    pub dirty: bool,
    #[serde(default)]
    pub line_ending_crlf: bool,
    /// Source view uses UTF-8 offsets. For legacy visual journals this held the rich position.
    #[serde(default)]
    pub cursor_byte: usize,
    pub cursor_prose: Option<usize>,
    #[serde(default)]
    pub draft_assets: Vec<String>,
    #[serde(default)]
    pub scroll_y_bits: u32,
    #[serde(default)]
    pub view_mode: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryJournal {
    pub version: u32,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub active_tab: usize,
    pub folder_root: Option<PathBuf>,
    #[serde(default)]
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

impl RecoveryJournal {
    /// Keep the workspace and named tabs so they reopen from disk. Drop only
    /// the unsaved changes, including untitled drafts which have no disk copy.
    pub fn discard_edits(&mut self) {
        let mut active = 0;
        let mut old_idx = 0;
        let mut kept = 0;
        self.docs.retain_mut(|doc| {
            let keep = !doc.dirty || doc.path.is_some();
            if keep {
                if old_idx <= self.active_tab {
                    active = kept;
                }
                kept += 1;
                if doc.dirty {
                    doc.dirty = false;
                    doc.content.clear();
                    doc.draft_assets.clear();
                }
            }
            old_idx += 1;
            keep
        });
        self.active_tab = active;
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
    load_journal(&recovery_journal_path(base_dir))
}

fn load_journal(path: &Path) -> Result<Option<RecoveryJournal>, String> {
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() as usize > MAX_RECOVERY_BYTES {
        return Err("Recovery journal exceeds 64 MiB safety limit".into());
    }
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    // A different version can have an entirely different document schema.
    // Missing version, docs, content or dirty must never default to an empty session.
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    let journal = serde_json::from_str::<RecoveryJournal>(&raw);
    let version = match &journal {
        Ok(journal) => journal.version,
        Err(err) => {
            serde_json::from_str::<Header>(&raw)
                .map_err(|_| format!("Corrupt recovery journal: {err}"))?
                .version
        }
    };
    if version != SESSION_VERSION {
        return Err(format!("Unsupported recovery journal version: {version}"));
    }
    journal
        .map(Some)
        .map_err(|e| format!("Corrupt recovery journal: {e}"))
}

/// Lock a sidecar, never the JSON file itself: atomic replacement would invalidate
/// a lock on the old file. The OS releases the lock even after a crash.
#[derive(Debug)]
struct JournalSlot {
    path: PathBuf,
    _lock: File,
}

impl JournalSlot {
    fn claim(path: PathBuf) -> Result<Option<Self>, String> {
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .map_err(|e| e.to_string())?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { path, _lock: lock })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.to_string()),
        }
    }

    fn acquire(base_dir: &Path) -> Result<Self, String> {
        let primary = recovery_journal_path(base_dir);
        let dir = primary.parent().unwrap();
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        for number in 0u32.. {
            let path = if number == 0 {
                primary.clone()
            } else {
                dir.join(format!("session-{number}.json"))
            };
            if let Some(slot) = Self::claim(path)? {
                return Ok(slot);
            }
        }
        Err("No free recovery slot".into())
    }

    fn load_or_preserve(
        &self,
        warnings: &mut Vec<String>,
    ) -> Result<Option<RecoveryJournal>, String> {
        match load_journal(&self.path) {
            Ok(journal) => Ok(journal),
            Err(err) => {
                // A unique directory prevents a second failure from replacing the first backup.
                let backup_dir = self.path.with_extension(format!(
                    "unreadable-{}",
                    chrono::Utc::now().timestamp_micros()
                ));
                fs::create_dir(&backup_dir).map_err(|e| format!("{err} ({e})"))?;
                let backup = backup_dir.join("session.json");
                fs::rename(&self.path, &backup).map_err(|e| format!("{err} ({e})"))?;
                warnings.push(format!("{err} ({})", backup.display()));
                Ok(None)
            }
        }
    }
}

#[derive(Debug, Default)]
struct WriterState {
    generation: u64,
    restored: bool,
    // Keep every imported file locked and intact until the combined journal is durable.
    imported: Vec<JournalSlot>,
}

impl WriterState {
    fn retire_imports(&mut self) -> Result<(), String> {
        while let Some(slot) = self.imported.last() {
            fs::remove_file(&slot.path).map_err(|e| e.to_string())?;
            self.imported.pop();
        }
        Ok(())
    }
}

// Bound the serialized form as well as the source. Quotes and control
// characters can expand substantially while writing JSON.
#[derive(Default)]
struct JournalBytes(Vec<u8>);

impl std::io::Write for JournalBytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_RECOVERY_BYTES - self.0.len() {
            return Err(std::io::Error::other(
                "Serialized recovery journal exceeds 64 MiB limit",
            ));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn encode_journal(journal: &RecoveryJournal) -> Result<Vec<u8>, String> {
    if journal.docs.len() > MAX_RECOVERY_DOCS {
        return Err("Recovery journal exceeds 100 documents".into());
    }
    if journal.docs.iter().map(|d| d.content.len()).sum::<usize>() > MAX_RECOVERY_BYTES {
        return Err("Recovery journal exceeds 64 MiB limit".into());
    }

    let mut json = JournalBytes::default();
    serde_json::to_writer(&mut json, journal).map_err(|e| e.to_string())?;
    Ok(json.0)
}

/// Ordered writer ensuring stale async checkpoints never overwrite newer generations.
#[derive(Debug)]
pub struct OrderedSessionWriter {
    slot: Result<JournalSlot, String>,
    state: Mutex<WriterState>,
}

impl OrderedSessionWriter {
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            slot: JournalSlot::acquire(&base_dir),
            state: Mutex::new(WriterState::default()),
        }
    }

    /// The first window collects drafts from exited windows. A live window's
    /// lock prevents us from displaying or clearing its documents.
    pub fn restore(&self, warnings: &mut Vec<String>) -> Result<Option<RecoveryJournal>, String> {
        let slot = self.slot.as_ref().map_err(Clone::clone)?;
        let mut state = self.state.lock().map_err(|e| e.to_string())?;
        if state.restored || state.generation != 0 {
            return Err("Session already started".into());
        }
        let mut restored = slot.load_or_preserve(warnings)?;
        if slot
            .path
            .file_name()
            .is_some_and(|name| name == "session.json")
        {
            let dir = slot.path.parent().unwrap();
            let mut paths = fs::read_dir(dir)
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|entry| entry.path())
                .filter(|p| {
                    p.extension().is_some_and(|ext| ext == "json")
                        && p.file_stem()
                            .and_then(|s| s.to_str())
                            .and_then(|s| s.strip_prefix("session-"))
                            .is_some_and(|s| s.parse::<u32>().is_ok())
                })
                .collect::<Vec<_>>();
            paths.sort();
            for path in paths {
                let other = match JournalSlot::claim(path) {
                    Ok(Some(other)) => other,
                    Ok(None) => continue,
                    Err(e) => {
                        warnings.push(e);
                        continue;
                    }
                };
                let mut pending = match other.load_or_preserve(warnings) {
                    Ok(Some(journal)) => journal,
                    Ok(None) => continue,
                    Err(e) => {
                        warnings.push(e);
                        continue;
                    }
                };
                pending.docs.retain(|d| d.dirty);
                if pending.docs.is_empty() {
                    continue;
                }
                let combined = restored.get_or_insert_with(RecoveryJournal::default);
                let previous_len = combined.docs.len();
                combined.docs.extend(pending.docs);
                if let Err(err) = encode_journal(combined) {
                    combined.docs.truncate(previous_len);
                    warnings.push(format!(
                        "{err}. Open another window to recover {}",
                        other.path.display()
                    ));
                    continue;
                }
                state.imported.push(other);
            }
        }
        state.restored = true;
        Ok(restored)
    }

    fn checked_slot(&self, state: &mut WriterState) -> Result<&JournalSlot, String> {
        let slot = self.slot.as_ref().map_err(Clone::clone)?;
        if !state.restored {
            // Never let a write or discard replace an unreadable journal.
            load_journal(&slot.path)?;
            state.restored = true;
        }
        Ok(slot)
    }

    pub fn write_if_newer(&self, mut journal: RecoveryJournal) -> Result<bool, String> {
        let mut state = self.state.lock().map_err(|e| e.to_string())?;
        if journal.generation <= state.generation {
            return Ok(false);
        }
        let slot = self.checked_slot(&mut state)?;
        journal.version = SESSION_VERSION;
        journal.recent_paths.truncate(MAX_RECENT_PATHS);
        let json = encode_journal(&journal)?;
        write_atomic_bytes(&slot.path, &json).map_err(|e| e.to_string())?;
        state.generation = journal.generation;
        state.retire_imports()?;
        Ok(true)
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|e| e.to_string())?;
        let slot = self.checked_slot(&mut state)?;
        state.retire_imports()?;
        if slot.path.try_exists().map_err(|e| e.to_string())? {
            fs::remove_file(&slot.path).map_err(|e| e.to_string())?;
        }
        state.generation = u64::MAX;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discard_retains_workspace_and_reopens_named_tabs_without_draft_text() {
        let mut session = RecoveryJournal {
            folder_root: Some("project".into()),
            recent_paths: vec!["A.md".into(), "B.md".into()],
            active_tab: 2,
            docs: vec![
                RecoveryDoc {
                    path: Some("A.md".into()),
                    ..Default::default()
                },
                RecoveryDoc {
                    dirty: true,
                    content: "temporary".into(),
                    ..Default::default()
                },
                RecoveryDoc {
                    dirty: true,
                    path: Some("B.md".into()),
                    content: "uncommitted".into(),
                    draft_assets: vec!["assets/img-test.png".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        session.discard_edits();
        assert_eq!(session.docs.len(), 2);
        assert_eq!(session.active_tab, 1);
        assert_eq!(session.folder_root, Some("project".into()));
        for (doc, path) in session.docs.iter().zip(&session.recent_paths) {
            assert_eq!(doc.path.as_ref(), Some(path));
            assert!(!doc.dirty && doc.content.is_empty() && doc.draft_assets.is_empty());
        }
        session.docs = vec![RecoveryDoc {
            dirty: true,
            ..Default::default()
        }];
        session.discard_edits();
        assert_eq!(session.active_tab, 0);
        assert!(session.docs.is_empty());
    }

    fn draft(title: &str) -> RecoveryJournal {
        RecoveryJournal {
            generation: 1,
            docs: vec![RecoveryDoc {
                title: title.into(),
                content: title.into(),
                dirty: true,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn concurrent_windows_isolate_drafts_and_merge_after_exit() {
        let temp = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(temp.path().to_owned());
        let first = open();
        let second = open();
        let mut warnings = Vec::new();
        first.write_if_newer(draft("A")).unwrap();
        second.write_if_newer(draft("B")).unwrap();
        drop(first);
        let primary = open();
        let active = primary.restore(&mut warnings).unwrap().unwrap();
        assert_eq!(active.docs.len(), 1);
        assert_eq!(active.docs[0].content, "A");
        drop(second);
        drop(primary);
        let combined = open();
        let mut journal = combined.restore(&mut warnings).unwrap().unwrap();
        assert!(warnings.is_empty());
        assert_eq!(journal.docs.len(), 2);
        assert_eq!(journal.docs[1].content, "B");
        let secondary = temp.path().join("recovery/session-1.json");
        assert!(secondary.exists());
        journal.generation = 2;
        combined.write_if_newer(journal).unwrap();
        assert!(!secondary.exists());
        drop(combined);
        assert_eq!(
            open().restore(&mut warnings).unwrap().unwrap().docs.len(),
            2
        );
    }

    #[test]
    fn failed_checkpoint_preserves_previous_generation() {
        let temp = tempfile::tempdir().unwrap();
        let writer = OrderedSessionWriter::new(temp.path().to_owned());
        writer.write_if_newer(draft("good")).unwrap();
        let mut too_many = draft("later");
        too_many.generation = 2;
        too_many
            .docs
            .resize(MAX_RECOVERY_DOCS + 1, RecoveryDoc::default());
        assert!(writer.write_if_newer(too_many).is_err());
        assert_eq!(
            load_recovery_journal(temp.path()).unwrap().unwrap(),
            draft("good")
        );
    }

    #[test]
    fn unsupported_session_is_preserved_across_next_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = recovery_journal_path(dir.path());
        let writer = OrderedSessionWriter::new(dir.path().to_owned());
        let original = r#"{"version":999,"generation":12}"#;
        fs::write(&path, original).unwrap();
        assert!(writer.write_if_newer(draft("new")).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let mut warnings = Vec::new();
        assert!(writer.restore(&mut warnings).unwrap().is_none());
        assert_eq!(warnings.len(), 1);
        writer.write_if_newer(draft("new")).unwrap();
        let backup = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .find(|f| f.path().is_dir())
            .unwrap()
            .path()
            .join("session.json");
        assert_eq!(fs::read_to_string(backup).unwrap(), original);
    }

    #[test]
    fn malformed_journals_are_not_treated_as_clean_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let path = recovery_journal_path(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for raw in [
            r#"{"docs":[]}"#,
            r#"{"version":1}"#,
            r#"{"version":1,"docs":[{"content":"未保存"}]}"#,
            r#"{"version":1,"docs":[{"dirty":true}]}"#,
        ] {
            fs::write(&path, raw).unwrap();
            let writer = OrderedSessionWriter::new(dir.path().to_owned());
            assert!(writer.clear().is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        }
        let legacy = r#"{"version":1,"docs":[{"content":"未保存","dirty":true,"cursor_byte":3}]}"#;
        fs::write(&path, legacy).unwrap();
        let doc = load_recovery_journal(dir.path())
            .unwrap()
            .unwrap()
            .docs
            .remove(0);
        assert!(doc.dirty);
        assert_eq!(doc.cursor_byte, 3);
        assert_eq!(doc.cursor_prose, None);
        assert!(doc.draft_assets.is_empty());
    }

    #[test]
    fn merging_over_capacity_leaves_the_other_session_intact() {
        let dir = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(dir.path().to_owned());
        let primary = open();
        let secondary = open();
        let mut full = draft("A");
        full.docs.resize(MAX_RECOVERY_DOCS, full.docs[0].clone());
        primary.write_if_newer(full).unwrap();
        secondary.write_if_newer(draft("B")).unwrap();
        drop((primary, secondary));
        let primary = open();
        let mut warnings = Vec::new();
        assert_eq!(
            primary.restore(&mut warnings).unwrap().unwrap().docs.len(),
            MAX_RECOVERY_DOCS
        );
        assert_eq!(warnings.len(), 1);
        let other = open().restore(&mut warnings).unwrap().unwrap();
        assert_eq!(other, draft("B"));
    }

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
