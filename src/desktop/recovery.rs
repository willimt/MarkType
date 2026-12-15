//! Asynchronous ordered recovery checkpoint coordinator.

use crate::session::{OrderedSessionWriter, RecoveryJournal};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

/// Session-local tab IDs and the exact document revisions in one snapshot.
type Revisions = std::collections::HashMap<usize, u64>;

struct Checkpoint {
    journal: RecoveryJournal,
    revisions: Revisions,
}

pub(crate) struct RecoveryCoordinator {
    next_gen: u64,
    last_sync: u64,
    // At most one snapshot may wait behind a slow disk write. Coalesce
    // before sending, rather than queueing multiple full copies of all tabs.
    pending: Arc<Mutex<Option<Checkpoint>>>,
    wake: mpsc::SyncSender<()>,
    completed: mpsc::Receiver<(u64, Result<Revisions, String>)>,
    committed: Revisions,
    pub failed: bool,
    writer: Arc<OrderedSessionWriter>,
}

impl RecoveryCoordinator {
    pub fn start(
        base_dir: PathBuf,
        warnings: &mut Vec<String>,
    ) -> Result<(Self, Option<RecoveryJournal>), String> {
        let writer = Arc::new(OrderedSessionWriter::new(base_dir));
        let restored = writer.restore(warnings)?;
        let pending = Arc::new(Mutex::new(None::<Checkpoint>));
        let jobs = pending.clone();
        let (wake, rx) = mpsc::sync_channel(1);
        let (result_tx, completed) = mpsc::channel();
        let background = writer.clone();
        std::thread::Builder::new()
            .name("marktype-recovery".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    let job = jobs.lock().expect("recovery queue poisoned").take();
                    let Some(job) = job else { continue };
                    let generation = job.journal.generation;
                    let result = match background.write_if_newer(job.journal) {
                        Ok(true) => Ok(job.revisions),
                        Ok(false) => continue,
                        Err(err) => Err(err),
                    };
                    if result_tx.send((generation, result)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        Ok((
            Self {
                next_gen: 1,
                last_sync: 0,
                pending,
                wake,
                completed,
                committed: Revisions::new(),
                failed: false,
                writer,
            },
            restored,
        ))
    }

    pub fn note_restored(&mut self, tab_id: usize, revision: u64) {
        self.committed.insert(tab_id, revision);
    }

    pub fn backed_up(&self, tab_id: usize, revision: u64) -> bool {
        !self.failed && self.committed.get(&tab_id) == Some(&revision)
    }

    pub fn poll(&mut self) -> Option<Result<(), String>> {
        // A failed exit can return control to the editor with older
        // acknowledgements still pending in the channel.
        let (generation, result) = self.completed.try_iter().last()?;
        if generation <= self.last_sync {
            return None;
        }
        self.failed = result.is_err();
        Some(result.map(|revisions| self.committed = revisions))
    }

    pub fn enqueue(
        &mut self,
        mut journal: RecoveryJournal,
        revisions: Revisions,
    ) -> Result<(), String> {
        journal.generation = self.next_gen;
        self.next_gen += 1;
        let mut pending = self.pending.lock().map_err(|err| {
            self.failed = true;
            err.to_string()
        })?;
        *pending = Some(Checkpoint { journal, revisions });
        match self.wake.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(())) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(())) => {
                self.failed = true;
                *pending = None;
                Err("Recovery worker stopped".into())
            }
        }
    }

    /// Synchronous checkpoint used before exit. A rejected write must not count as success.
    pub fn flush_sync(&mut self, mut journal: RecoveryJournal) -> Result<(), String> {
        journal.generation = self.next_gen;
        self.next_gen += 1;
        self.last_sync = journal.generation;
        let result = match self.writer.write_if_newer(journal) {
            Ok(true) => Ok(()),
            Ok(false) => Err("Recovery checkpoint was not committed".into()),
            Err(err) => Err(err),
        };
        self.failed = result.is_err();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{RecoveryDoc, load_recovery_journal, recovery_journal_path};

    #[test]
    fn backup_status_follows_committed_revision_and_reports_failed_retries() {
        let dir = tempfile::tempdir().unwrap();
        let (mut c, _) = RecoveryCoordinator::start(dir.path().into(), &mut Vec::new()).unwrap();
        c.note_restored(7, 0);
        assert!(c.backed_up(7, 0));
        assert!(!c.backed_up(7, 1));
        let path = recovery_journal_path(dir.path());
        std::fs::create_dir(&path).unwrap();
        let wait = |c: &mut RecoveryCoordinator| {
            let start = std::time::Instant::now();
            loop {
                if let Some(done) = c.poll() {
                    return done;
                }
                assert!(start.elapsed() < std::time::Duration::from_secs(5));
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        c.enqueue(RecoveryJournal::default(), Revisions::from([(7, 1)]))
            .unwrap();
        assert!(wait(&mut c).is_err());
        assert!(c.failed && !c.backed_up(7, 1));
        std::fs::remove_dir(&path).unwrap();
        c.enqueue(RecoveryJournal::default(), Revisions::from([(7, 2)]))
            .unwrap();
        assert!(!c.backed_up(7, 2));
        wait(&mut c).unwrap();
        assert!(c.backed_up(7, 2));
        assert!(!c.backed_up(7, 3));
        assert!(!c.backed_up(8, 2));
    }

    #[test]
    fn discard_commits_clean_workspace_after_queued_draft() {
        let dir = tempfile::tempdir().unwrap();
        let (mut coordinator, _) =
            RecoveryCoordinator::start(dir.path().into(), &mut Vec::new()).unwrap();
        let path = dir.path().join("saved.md");
        let mut journal = RecoveryJournal {
            folder_root: Some(dir.path().into()),
            recent_paths: vec![path.clone()],
            docs: vec![
                RecoveryDoc {
                    path: Some(path.clone()),
                    content: "unsaved edits".into(),
                    dirty: true,
                    ..Default::default()
                },
                RecoveryDoc {
                    content: "draft".into(),
                    dirty: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        coordinator
            .enqueue(journal.clone(), Revisions::new())
            .unwrap();
        journal.discard_edits();
        coordinator.flush_sync(journal).unwrap();
        let saved = load_recovery_journal(dir.path()).unwrap().unwrap();
        assert_eq!(saved.generation, 2);
        assert_eq!(saved.folder_root.as_deref(), Some(dir.path()));
        assert_eq!(saved.recent_paths, std::slice::from_ref(&path));
        assert_eq!(saved.docs.len(), 1);
        assert_eq!(saved.docs[0].path.as_ref(), Some(&path));
        assert!(!saved.docs[0].dirty && saved.docs[0].content.is_empty());
    }

    #[test]
    fn failed_exit_checkpoint_can_be_retried_without_losing_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let mut warnings = Vec::new();
        let (mut coordinator, previous) =
            RecoveryCoordinator::start(dir.path().to_owned(), &mut warnings).unwrap();
        assert!(previous.is_none() && warnings.is_empty());
        let path = recovery_journal_path(dir.path());
        // A directory at the file path forces an atomic rename failure.
        std::fs::create_dir(&path).unwrap();
        let journal = RecoveryJournal {
            docs: vec![RecoveryDoc {
                content: "草稿🙂".into(),
                draft_assets: vec!["assets/img-1.png".into()],
                dirty: true,
                view_mode: "reading".into(),
                cursor_prose: Some(5),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(coordinator.flush_sync(journal.clone()).is_err());
        assert!(coordinator.failed);
        std::fs::remove_dir(&path).unwrap();
        coordinator.flush_sync(journal.clone()).unwrap();
        assert!(!coordinator.failed);
        let saved = load_recovery_journal(dir.path()).unwrap().unwrap();
        assert_eq!(saved.docs, journal.docs);
        assert_eq!(saved.generation, 2);
    }
}
