//! Bounded, versioned crash recovery checkpoints and session persistence.
//!
//! Recovery journals live exclusively under the app config directory and never
//! mutate user `.md` files on disk.

use crate::storage::{sha256_hex, write_atomic_bytes};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, TryLockError};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const SESSION_VERSION: u32 = 1;
pub const MAX_RECOVERY_DOCS: usize = 100;
pub const MAX_RECENT_PATHS: usize = 20;
/// Limit for a single draft or a JSON file, including legacy inline sessions.
pub const MAX_RECOVERY_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SESSION_TEXT_BYTES: usize = 512 * 1024 * 1024;
const INLINE_BYTES: usize = 64 * 1024;
const SPLIT_VERSION: u32 = 2;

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub initial_welcome: bool,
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedTabEntry {
    pub path: PathBuf,
    #[serde(default)]
    pub view_mode: String,
    #[serde(default)]
    pub cursor: usize,
    #[serde(default)]
    pub scroll_bits: u32,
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
    #[serde(default)]
    pub closed_tabs: Vec<ClosedTabEntry>,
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
            closed_tabs: Vec::new(),
            docs: Vec::new(),
        }
    }
}

impl RecoveryJournal {
    /// A clean named tab will reopen from disk. Restore a second window's
    /// draft in that slot instead of opening two tabs for the same file.
    /// Two edited versions must both survive, even if their paths match.
    fn merge_drafts(&mut self, drafts: Vec<RecoveryDoc>) -> Result<(), String> {
        let original_len = self.docs.len();
        let mut replaced = Vec::new();
        for mut draft in drafts {
            let slot = draft.path.as_deref().and_then(|path| {
                self.docs[..original_len].iter().position(|existing| {
                    !existing.dirty
                        && existing.content.is_empty()
                        && existing.path.as_deref().is_some_and(|other| {
                            crate::preferences::same_workspace_path(path, other)
                        })
                })
            });
            if let Some(index) = slot {
                draft.pinned |= self.docs[index].pinned;
                replaced.push((index, std::mem::replace(&mut self.docs[index], draft)));
            } else {
                self.docs.push(draft);
            }
        }
        if let Err(error) = SplitManifest::check_merge(self) {
            self.docs.truncate(original_len);
            for (index, original) in replaced {
                self.docs[index] = original;
            }
            return Err(error);
        }
        Ok(())
    }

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
    let mut warnings = Vec::new();
    let journal = read_journal(path, &mut warnings)?;
    if warnings.is_empty() {
        Ok(journal)
    } else {
        Err(warnings.join("\n"))
    }
}

/// The ordinary v1 journal remains the in-memory API. v2 is a disk envelope
/// with a parallel list of body references, indexed by tab order (IDs may
/// repeat when merging sessions). None means the text is inline.
#[derive(Serialize, Deserialize)]
struct SplitManifest {
    #[serde(flatten)]
    journal: RecoveryJournal,
    bodies: Vec<Option<Body>>,
}

#[derive(Serialize, Deserialize)]
struct Body {
    sha256: String,
    bytes: usize,
    #[serde(skip)]
    content: String,
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|ch| ch.is_ascii_hexdigit())
}

fn read_text(path: &Path, limit: usize) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(format!(
            "Invalid recovery file or size limit exceeded: {}",
            path.display()
        ));
    }
    let mut text = String::with_capacity(meta.len() as usize);
    File::open(path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() > limit {
        return Err("Recovery file grew beyond its size limit".into());
    }
    Ok(text)
}

impl Body {
    fn read(&self, dir: &Path) -> Result<String, String> {
        if !valid_digest(&self.sha256) || dir.is_symlink() {
            return Err("Invalid recovery body reference".into());
        }
        let text = read_text(&dir.join(&self.sha256), self.bytes)?;
        if text.len() != self.bytes || sha256_hex(text.as_bytes()) != self.sha256 {
            return Err("Recovery body checksum mismatch".into());
        }
        Ok(text)
    }
}

fn read_journal(
    path: &Path,
    warnings: &mut Vec<String>,
) -> Result<Option<RecoveryJournal>, String> {
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let raw = read_text(path, MAX_RECOVERY_BYTES)?;
    // A different version can have an entirely different document schema.
    // Missing version, docs, content or dirty must never default to an empty session.
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    let corrupt = |err| format!("Corrupt recovery journal: {err}");
    let Header { version } = serde_json::from_str(&raw).map_err(corrupt)?;
    if version == SESSION_VERSION {
        let journal: RecoveryJournal = serde_json::from_str(&raw).map_err(corrupt)?;
        check_limits(&journal, &[])?;
        return Ok(Some(journal));
    }
    if version != SPLIT_VERSION {
        return Err(format!("Unsupported recovery journal version: {version}"));
    }
    let SplitManifest {
        mut journal,
        bodies,
    } = serde_json::from_str(&raw).map_err(corrupt)?;
    if journal.docs.len() != bodies.len() {
        return Err("Recovery body count mismatch".into());
    }
    // Validate total allocations before reading any referenced files.
    check_limits(&journal, &bodies)?;
    let dir = path.with_extension("parts");
    let active = journal.active_tab;
    journal.version = SESSION_VERSION;
    journal.active_tab = 0;
    let docs = std::mem::take(&mut journal.docs);
    for (index, (mut doc, body)) in docs.into_iter().zip(bodies).enumerate() {
        if let Some(body) = body {
            if !doc.content.is_empty() {
                return Err("Ambiguous inline and external recovery content".into());
            }
            match body.read(&dir) {
                Ok(content) => doc.content = content,
                Err(err) => {
                    // Never substitute empty text for an unreadable draft.
                    warnings.push(format!("{} ({}): {err}", doc.title, body.sha256));
                    continue;
                }
            }
        }
        if index <= active {
            journal.active_tab = journal.docs.len();
        }
        journal.docs.push(doc);
    }
    Ok(Some(journal))
}

/// Lock a sidecar, never the JSON file itself: atomic replacement would invalidate
/// a lock on the old file. The OS releases the lock even after a crash.
#[derive(Debug)]
struct JournalSlot {
    path: PathBuf,
    _lock: File,
    archive_error: Option<String>,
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
            Ok(()) => Ok(Some(Self {
                archive_error: repair_detached_backups(&path).err(),
                path,
                _lock: lock,
            })),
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
        if let Some(err) = &self.archive_error {
            warnings.push(format!(
                "Preserving {}: {err}",
                self.path.with_extension("parts").display()
            ));
        }
        let before = warnings.len();
        let recovered = match read_journal(&self.path, warnings) {
            Ok(journal) if before == warnings.len() => return Ok(journal),
            Ok(partial) => partial,
            Err(err) => {
                warnings.push(err);
                None
            }
        };
        // Quarantine the manifest AND its slot-local bodies before reusing
        // this slot. Intact drafts are returned even if a sibling is damaged.
        let backup_dir = self.path.with_extension(format!(
            "unreadable-{}",
            chrono::Utc::now().timestamp_micros()
        ));
        fs::create_dir(&backup_dir).map_err(|e| e.to_string())?;
        let backup = backup_dir.join("session.json");
        let parts = self.path.with_extension("parts");
        let has_parts =
            self.archive_error.is_none() && parts.try_exists().map_err(|e| e.to_string())?;
        fs::rename(&self.path, &backup).map_err(|e| e.to_string())?;
        if has_parts && let Err(err) = fs::rename(&parts, backup.with_extension("parts")) {
            let _ = fs::rename(&backup, &self.path);
            return Err(format!("Could not preserve recovery bodies: {err}"));
        }
        warnings[before].push_str(&format!(" ({})", backup.display()));
        Ok(recovered)
    }
}

/// An older build quarantines a v2 JSON file but leaves the bodies in the
/// original slot. The same state can result from a crash between renames.
/// Repair each archive while holding the slot lock, before reusing any files.
fn repair_detached_backups(path: &Path) -> Result<(), String> {
    let parts = path.with_extension("parts");
    let io_error = |e: std::io::Error| e.to_string();
    if !parts.try_exists().map_err(io_error)? {
        return Ok(());
    }
    let prefix = format!(
        "{}.unreadable-",
        path.file_stem().unwrap().to_string_lossy()
    );
    for entry in fs::read_dir(path.parent().unwrap()).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        if !entry.file_name().to_string_lossy().starts_with(&prefix)
            || !entry.file_type().map_err(io_error)?.is_dir()
        {
            continue;
        }
        let backup = entry.path().join("session.json");
        if !backup.try_exists().map_err(io_error)? {
            continue;
        }
        let raw = read_text(&backup, MAX_RECOVERY_BYTES)?;
        let Ok(manifest) = serde_json::from_str::<SplitManifest>(&raw) else {
            // Ordinary corrupt or unsupported v1 backups have no external bodies.
            continue;
        };
        if manifest.journal.version != SPLIT_VERSION {
            continue;
        }
        check_limits(&manifest.journal, &manifest.bodies)?;
        let dest = backup.with_extension("parts");
        if dest.is_symlink() || parts.is_symlink() {
            return Err("Refusing linked recovery directory".into());
        }
        for body in manifest.bodies.iter().flatten() {
            if !valid_digest(&body.sha256) {
                return Err("Invalid archived recovery body reference".into());
            }
            if !parts.join(&body.sha256).try_exists().map_err(io_error)? {
                continue;
            }
            let target = dest.join(&body.sha256);
            if target.try_exists().map_err(io_error)? {
                // A previous repair may have stopped midway. Never overwrite
                // an existing archive file or collect its only intact copy.
                body.read(&dest)?;
            } else {
                let text = body.read(&parts)?;
                write_atomic_bytes(&target, text.as_bytes()).map_err(|err| err.to_string())?;
            }
        }
    }
    Ok(())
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
            prune_bodies(slot, &[]);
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

fn check_limits(journal: &RecoveryJournal, bodies: &[Option<Body>]) -> Result<(), String> {
    if journal.docs.len() > MAX_RECOVERY_DOCS {
        return Err("Recovery journal exceeds 100 documents".into());
    }
    let mut total = 0;
    for bytes in journal
        .docs
        .iter()
        .map(|d| d.content.len())
        .chain(bodies.iter().flatten().map(|b| b.bytes))
    {
        if bytes > MAX_RECOVERY_BYTES {
            return Err("A recovery document exceeds 64 MiB".into());
        }
        total += bytes;
        if total > MAX_SESSION_TEXT_BYTES {
            return Err("Recovery session exceeds 512 MiB of text".into());
        }
    }
    Ok(())
}

impl SplitManifest {
    fn stage(mut journal: RecoveryJournal) -> Self {
        let bodies = journal
            .docs
            .iter_mut()
            .map(|doc| {
                if doc.content.len() <= INLINE_BYTES {
                    return None;
                }
                let content = std::mem::take(&mut doc.content);
                Some(Body {
                    sha256: sha256_hex(content.as_bytes()),
                    bytes: content.len(),
                    content,
                })
            })
            .collect::<Vec<_>>();
        if bodies.iter().any(Option::is_some) {
            journal.version = SPLIT_VERSION;
        }
        Self { journal, bodies }
    }

    fn encode(&self) -> Result<Vec<u8>, String> {
        let mut json = JournalBytes::default();
        if self.journal.version == SPLIT_VERSION {
            serde_json::to_writer(&mut json, self)
        } else {
            serde_json::to_writer(&mut json, &self.journal)
        }
        .map_err(|e| e.to_string())?;
        Ok(json.0)
    }

    // A merge must fit the same metadata and body budgets as a real commit,
    // without copying the drafts or writing to either window's slot.
    fn check_merge(journal: &mut RecoveryJournal) -> Result<(), String> {
        check_limits(journal, &[])?;
        let mut staged = Self::stage(std::mem::take(journal));
        let result = staged.encode().map(|_| ());
        for (doc, body) in staged.journal.docs.iter_mut().zip(staged.bodies) {
            if let Some(body) = body {
                doc.content = body.content;
            }
        }
        staged.journal.version = SESSION_VERSION;
        *journal = staged.journal;
        result
    }

    fn commit(&self, slot: &JournalSlot) -> Result<(), String> {
        let json = self.encode()?;
        let path = &slot.path;
        let dir = path.with_extension("parts");
        let mut written = HashSet::new();
        for body in self.bodies.iter().flatten() {
            if !written.insert(&body.sha256) {
                continue;
            }
            if dir.is_symlink() {
                return Err("Refusing linked recovery directory".into());
            }
            let file = dir.join(&body.sha256);
            if file.try_exists().map_err(|e| e.to_string())? && body.read(&dir).is_ok() {
                continue;
            }
            write_atomic_bytes(&file, body.content.as_bytes()).map_err(|e| e.to_string())?;
        }
        // This rename is the only commit point. Until it succeeds all files
        // referenced by the previous manifest must remain in place.
        write_atomic_bytes(path, &json).map_err(|e| e.to_string())?;
        prune_bodies(slot, &self.bodies);
        Ok(())
    }
}

/// The caller owns this window's slot lock. Never collect another window's
/// files, quarantined sessions, draft images or unrelated directory entries.
fn prune_bodies(slot: &JournalSlot, live: &[Option<Body>]) {
    if slot.archive_error.is_some() {
        return;
    }
    let dir = slot.path.with_extension("parts");
    if dir.is_symlink() {
        return;
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(hash) = name.to_str()
            && valid_digest(hash)
            && !live.iter().flatten().any(|body| body.sha256 == hash)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
    if live.iter().all(Option::is_none) {
        let _ = fs::remove_dir(dir);
    }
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
                    p.extension()
                        .is_some_and(|ext| ext == "json" || ext == "parts")
                        && p.file_stem()
                            .and_then(|s| s.to_str())
                            .and_then(|s| s.strip_prefix("session-"))
                            .is_some_and(|s| s.parse::<u32>().is_ok())
                })
                .map(|p| p.with_extension("json"))
                .collect::<Vec<_>>();
            paths.sort();
            paths.dedup();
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
                if let Err(err) = combined.merge_drafts(pending.docs) {
                    warnings.push(format!(
                        "{err}. Open another window to recover {}",
                        other.path.display()
                    ));
                    continue;
                }
                if other.path.exists() {
                    state.imported.push(other);
                }
            }
        }
        if let Some(journal) = restored.as_mut()
            && let Some(base) = slot.path.parent().and_then(Path::parent)
        {
            let legacy = std::env::temp_dir().join("marktype-unsaved-assets");
            let durable = crate::storage::recovery_assets_dir(base);
            for doc in &mut journal.docs {
                crate::storage::restore_draft_images(
                    &doc.content,
                    doc.path.is_none(),
                    &mut doc.draft_assets,
                    &legacy,
                    &durable,
                    warnings,
                );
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
        check_limits(&journal, &[])?;
        let generation = journal.generation;
        SplitManifest::stage(journal).commit(slot)?;
        state.generation = generation;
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
        prune_bodies(slot, &[]);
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

    fn large_draft(title: &str, ch: &str) -> RecoveryJournal {
        let mut journal = draft(title);
        journal.docs[0].content = ch.repeat(INLINE_BYTES + 1);
        journal
    }

    /// v0.3.1 moved unknown JSON into this directory, without the parts.
    fn quarantine_json_only(path: &Path) -> PathBuf {
        let dir = path.with_extension("unreadable-1729000000000000");
        fs::create_dir(&dir).unwrap();
        let backup = dir.join("session.json");
        fs::rename(path, &backup).unwrap();
        backup
    }

    #[test]
    fn downgrade_archives_survive_the_next_save_and_secondary_retirement() {
        let temp = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(temp.path().into());
        let path = recovery_journal_path(temp.path());
        let secondary = path.with_file_name("session-1.json");
        let first = open();
        let second = open();
        first.write_if_newer(large_draft("primary", "a")).unwrap();
        second
            .write_if_newer(large_draft("secondary", "b"))
            .unwrap();
        drop((first, second));
        let a = quarantine_json_only(&path);
        let b = quarantine_json_only(&secondary);
        // The old app then wrote ordinary v1 journals to both slots.
        fs::write(&path, serde_json::to_vec(&draft("new-A")).unwrap()).unwrap();
        fs::write(&secondary, serde_json::to_vec(&draft("new-B")).unwrap()).unwrap();
        let writer = open();
        let mut warnings = Vec::new();
        let mut restored = writer.restore(&mut warnings).unwrap().unwrap();
        assert!(warnings.is_empty());
        assert_eq!(restored.docs.len(), 2);
        restored.generation += 1;
        writer.write_if_newer(restored).unwrap();
        assert!(!path.with_extension("parts").exists());
        assert!(!secondary.with_extension("parts").exists());
        assert_eq!(
            load_journal(&a).unwrap().unwrap(),
            large_draft("primary", "a")
        );
        assert_eq!(
            load_journal(&b).unwrap().unwrap(),
            large_draft("secondary", "b")
        );
    }

    #[test]
    fn detached_secondary_without_a_replacement_manifest_is_repaired_only_after_unlock() {
        let temp = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(temp.path().into());
        let first = open();
        let second = open();
        second
            .write_if_newer(large_draft("secondary", "b"))
            .unwrap();
        let path = recovery_journal_path(temp.path()).with_file_name("session-1.json");
        let backup = quarantine_json_only(&path);
        first.restore(&mut Vec::new()).unwrap();
        assert!(!backup.with_extension("parts").exists());
        drop((first, second));
        open().restore(&mut Vec::new()).unwrap();
        assert_eq!(
            load_journal(&backup).unwrap().unwrap(),
            large_draft("secondary", "b")
        );
    }

    #[test]
    fn failed_downgrade_repair_retains_the_live_parts_for_retry() {
        let temp = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(temp.path().into());
        let path = recovery_journal_path(temp.path());
        open().write_if_newer(large_draft("original", "a")).unwrap();
        let backup = quarantine_json_only(&path);
        let blocked = backup.with_extension("parts");
        fs::write(&blocked, "unrelated").unwrap();
        let writer = open();
        let mut warnings = Vec::new();
        assert!(writer.restore(&mut warnings).unwrap().is_none());
        assert!(!warnings.is_empty());
        writer.write_if_newer(draft("new")).unwrap();
        writer.clear().unwrap();
        drop(writer);
        assert_eq!(fs::read_to_string(&blocked).unwrap(), "unrelated");
        assert!(path.with_extension("parts").exists());
        fs::remove_file(blocked).unwrap();
        open().write_if_newer(draft("retried")).unwrap();
        assert_eq!(
            load_journal(&backup).unwrap().unwrap(),
            large_draft("original", "a")
        );
        assert!(!path.with_extension("parts").exists());
    }

    #[test]
    fn two_max_size_documents_restore_even_if_json_escaping_would_expand_them() {
        let dir = tempfile::tempdir().unwrap();
        let size = crate::storage::MAX_DOC_BYTES as usize;
        let chars = ["\n", "\""];
        let journal = RecoveryJournal {
            generation: 1,
            active_tab: 1,
            docs: chars
                .iter()
                .enumerate()
                .map(|(id, ch)| RecoveryDoc {
                    id,
                    content: ch.repeat(size),
                    dirty: true,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let writer = OrderedSessionWriter::new(dir.path().into());
        assert!(writer.write_if_newer(journal).unwrap());
        let path = recovery_journal_path(dir.path());
        assert!(fs::metadata(&path).unwrap().len() < INLINE_BYTES as u64);
        let restored = load_recovery_journal(dir.path()).unwrap().unwrap();
        assert_eq!(restored.active_tab, 1);
        assert_eq!(restored.docs.len(), 2);
        for (doc, ch) in restored.docs.iter().zip(chars) {
            assert_eq!(doc.content.len(), size);
            assert!(doc.content.bytes().all(|b| b == ch.as_bytes()[0]));
        }
    }

    #[test]
    fn failed_body_write_keeps_previous_checkpoint_and_retry_collects_stale_parts() {
        let temp = tempfile::tempdir().unwrap();
        let writer = OrderedSessionWriter::new(temp.path().into());
        let path = recovery_journal_path(temp.path());
        let dir = path.with_extension("parts");
        let prior = large_draft("prior", "a");
        writer.write_if_newer(prior.clone()).unwrap();
        let mut next = large_draft("next", "b");
        next.generation = 2;
        next.docs.extend(large_draft("blocked", "c").docs);
        let blocked = dir.join(sha256_hex(next.docs[1].content.as_bytes()));
        fs::create_dir(&blocked).unwrap();
        assert!(writer.write_if_newer(next.clone()).is_err());
        assert_eq!(load_recovery_journal(temp.path()).unwrap().unwrap(), prior);
        fs::remove_dir(&blocked).unwrap();
        assert!(writer.write_if_newer(next.clone()).unwrap());
        assert_eq!(load_recovery_journal(temp.path()).unwrap().unwrap(), next);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        writer.clear().unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn legacy_inline_session_and_secondary_parts_merge_only_after_commit() {
        let temp = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(temp.path().to_owned());
        let first = open();
        let second = open();
        let path = recovery_journal_path(temp.path());
        let legacy = large_draft("legacy", "a");
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        second.write_if_newer(large_draft("other", "b")).unwrap();
        let other_parts = path.with_file_name("session-1.parts");
        drop((first, second));
        let writer = open();
        let mut combined = writer.restore(&mut Vec::new()).unwrap().unwrap();
        assert_eq!(combined.docs.len(), 2);
        assert_eq!(combined.docs[0].content, legacy.docs[0].content);
        assert!(other_parts.exists());
        combined.generation += 1;
        writer.write_if_newer(combined.clone()).unwrap();
        assert!(!other_parts.exists());
        assert_eq!(
            load_recovery_journal(temp.path()).unwrap().unwrap(),
            combined
        );
    }

    #[test]
    fn corrupt_body_is_quarantined_and_intact_siblings_are_restored() {
        let temp = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(temp.path().to_owned());
        let path = recovery_journal_path(temp.path());
        let mut journal = large_draft("damaged", "x");
        let hash = sha256_hex(journal.docs[0].content.as_bytes());
        journal.docs.extend(large_draft("safe", "y").docs);
        journal.docs.extend(draft("note").docs);
        journal.active_tab = 2;
        open().write_if_newer(journal).unwrap();
        fs::write(
            path.with_extension("parts").join(&hash),
            "z".repeat(INLINE_BYTES + 1),
        )
        .unwrap();
        assert!(load_recovery_journal(temp.path()).is_err());
        let writer = open();
        assert!(writer.clear().is_err());
        let mut warnings = Vec::new();
        let restored = writer.restore(&mut warnings).unwrap().unwrap();
        assert!(warnings[0].contains("damaged"));
        assert_eq!(restored.active_tab, 1);
        assert_eq!(restored.docs[0].content, "y".repeat(INLINE_BYTES + 1));
        assert_eq!(restored.docs[1].content, "note");
        writer.write_if_newer(restored).unwrap();
        let backup = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("session.unreadable-")
            })
            .unwrap()
            .path();
        assert!(backup.join("session.json").is_file());
        assert!(backup.join("session.parts").join(hash).is_file());
    }

    #[test]
    fn invalid_or_oversized_body_references_are_rejected_before_loading() {
        let temp = tempfile::tempdir().unwrap();
        let writer = OrderedSessionWriter::new(temp.path().into());
        let path = recovery_journal_path(temp.path());
        let mut manifest = SplitManifest::stage(large_draft("a", "a"));
        let body = manifest.bodies[0].as_mut().unwrap();
        body.sha256 = "../other".into();
        fs::write(&path, manifest.encode().unwrap()).unwrap();
        assert!(writer.clear().is_err());
        manifest.bodies[0].as_mut().unwrap().bytes = usize::MAX;
        fs::write(&path, manifest.encode().unwrap()).unwrap();
        assert!(
            load_recovery_journal(temp.path())
                .unwrap_err()
                .contains("64 MiB")
        );
        let bodies = (0..9)
            .map(|_| {
                Some(Body {
                    sha256: "0".repeat(64),
                    bytes: MAX_RECOVERY_BYTES,
                    content: String::new(),
                })
            })
            .collect::<Vec<_>>();
        assert!(
            check_limits(&RecoveryJournal::default(), &bodies)
                .unwrap_err()
                .contains("512 MiB")
        );
    }

    #[test]
    fn restored_draft_uses_durable_images_and_keeps_text_if_one_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(dir.path().to_owned());
        let images = crate::storage::recovery_assets_dir(dir.path());
        let (path, rel) = crate::storage::save_image_in(&images, "assets", b"shot", "png").unwrap();
        let markdown = format!("![shot]({rel})");
        let mut journal = draft(&markdown);
        journal.docs[0].draft_assets.push(rel);
        open().write_if_newer(journal.clone()).unwrap();
        let mut warnings = Vec::new();
        assert_eq!(open().restore(&mut warnings).unwrap().unwrap(), journal);
        assert!(warnings.is_empty());
        fs::remove_file(&path).unwrap();
        assert_eq!(open().restore(&mut warnings).unwrap().unwrap(), journal);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(path.file_name().unwrap().to_str().unwrap()));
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
        assert!(!doc.pinned && !doc.initial_welcome);
        assert_eq!(doc.cursor_byte, 3);
        assert_eq!(doc.cursor_prose, None);
        assert!(doc.draft_assets.is_empty());
    }

    #[test]
    fn pinned_state_and_welcome_identity_survive_session_restore_and_draft_merge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let mut main = RecoveryJournal {
            generation: 1,
            docs: vec![
                RecoveryDoc {
                    path: Some(path.clone()),
                    pinned: true,
                    ..Default::default()
                },
                RecoveryDoc {
                    initial_welcome: true,
                    content: "Welcome".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        main.merge_drafts(vec![RecoveryDoc {
            path: Some(path),
            content: "draft".into(),
            dirty: true,
            ..Default::default()
        }])
        .unwrap();
        assert!(main.docs[0].pinned && main.docs[0].dirty);
        let writer = OrderedSessionWriter::new(dir.path().to_owned());
        writer.write_if_newer(main.clone()).unwrap();
        assert_eq!(load_recovery_journal(dir.path()).unwrap(), Some(main));
    }

    #[test]
    fn secondary_draft_replaces_a_clean_active_tab_even_at_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let open = || OrderedSessionWriter::new(dir.path().to_owned());
        let first = open();
        let second = open();
        let path = dir.path().join("河岸.md");
        let mut main = RecoveryJournal {
            generation: 1,
            active_tab: 3,
            docs: vec![RecoveryDoc::default(); MAX_RECOVERY_DOCS],
            ..Default::default()
        };
        main.docs[3].path = Some(path.clone());
        let mut other = large_draft("河岸.md", "水");
        other.docs[0].path = Some(path);
        other.docs[0].cursor_prose = Some(42);
        first.write_if_newer(main).unwrap();
        second.write_if_newer(other.clone()).unwrap();
        drop((first, second));

        let writer = open();
        let mut warnings = Vec::new();
        let mut restored = writer.restore(&mut warnings).unwrap().unwrap();
        assert!(warnings.is_empty());
        assert_eq!(restored.active_tab, 3);
        assert_eq!(restored.docs.len(), MAX_RECOVERY_DOCS);
        assert_eq!(restored.docs[3], other.docs[0]);
        let secondary = dir.path().join("recovery/session-1.json");
        assert!(secondary.exists());
        restored.generation += 1;
        writer.write_if_newer(restored).unwrap();
        assert!(!secondary.exists());
        assert_eq!(
            load_recovery_journal(dir.path()).unwrap().unwrap().docs[3],
            other.docs[0]
        );
    }

    #[test]
    fn distinct_drafts_survive_and_a_failed_merge_restores_every_replaced_slot() {
        let path = Some(PathBuf::from("shared.md"));
        let mut journal = draft("first edit");
        journal.docs[0].path = path.clone();
        let mut other = draft("second edit").docs.remove(0);
        other.path = path.clone();
        journal.merge_drafts(vec![other.clone()]).unwrap();
        assert_eq!(journal.docs[0].content, "first edit");
        assert_eq!(journal.docs[1], other);

        journal.docs = vec![RecoveryDoc::default(); MAX_RECOVERY_DOCS];
        journal.docs[2].path = path;
        let original = journal.clone();
        assert!(
            journal
                .merge_drafts(vec![other, draft("extra").docs.remove(0)])
                .is_err()
        );
        assert_eq!(journal, original);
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

    #[test]
    fn closed_tabs_round_trip_and_missing_field_defaults_empty() {
        let legacy: RecoveryJournal = serde_json::from_str(
            r#"{"version":1,"generation":1,"active_tab":0,"folder_root":null,"recent_paths":[],"docs":[]}"#,
        )
        .unwrap();
        assert!(legacy.closed_tabs.is_empty());

        let dir = tempfile::tempdir().unwrap();
        let writer = OrderedSessionWriter::new(dir.path().to_path_buf());
        let journal = RecoveryJournal {
            generation: 1,
            closed_tabs: vec![ClosedTabEntry {
                path: dir.path().join("note.md"),
                view_mode: "source".into(),
                cursor: 42,
                scroll_bits: (-128.0f32).to_bits(),
            }],
            ..Default::default()
        };
        assert!(writer.write_if_newer(journal).unwrap());
        let loaded = load_recovery_journal(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.closed_tabs.len(), 1);
        assert_eq!(loaded.closed_tabs[0].view_mode, "source");
        assert_eq!(loaded.closed_tabs[0].cursor, 42);
    }
}
