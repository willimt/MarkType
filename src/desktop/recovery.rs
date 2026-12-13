//! Asynchronous ordered recovery checkpoint coordinator.

use crate::session::{OrderedSessionWriter, RecoveryJournal};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

pub(crate) struct RecoveryCoordinator {
    next_gen: AtomicU64,
    tx: Mutex<Option<mpsc::Sender<RecoveryJournal>>>,
    writer: Arc<OrderedSessionWriter>,
}

impl RecoveryCoordinator {
    pub fn start(base_dir: PathBuf, preview: bool) -> Self {
        let writer = Arc::new(OrderedSessionWriter::new(base_dir));
        let (tx, rx) = mpsc::channel::<RecoveryJournal>();

        if !preview {
            let w_clone = writer.clone();
            let _ = std::thread::Builder::new()
                .name("marktype-recovery".into())
                .spawn(move || {
                    while let Ok(mut job) = rx.recv() {
                        // Drain queued older jobs and persist only the newest snapshot
                        while let Ok(newer) = rx.try_recv() {
                            if newer.generation > job.generation {
                                job = newer;
                            }
                        }
                        let _ = w_clone.write_if_newer(job);
                    }
                });
        }

        Self {
            next_gen: AtomicU64::new(1),
            tx: Mutex::new(if preview { None } else { Some(tx) }),
            writer,
        }
    }

    pub fn enqueue(&self, mut journal: RecoveryJournal) {
        let generation = self.next_gen.fetch_add(1, Ordering::SeqCst);
        journal.generation = generation;
        if let Ok(guard) = self.tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send(journal);
        }
    }

    /// Synchronous checkpoint write used right before app exit.
    pub fn flush_sync(&self, mut journal: RecoveryJournal) {
        let generation = self.next_gen.fetch_add(1, Ordering::SeqCst);
        journal.generation = generation;
        if self
            .tx
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|_| ()))
            .is_some()
        {
            let _ = self.writer.write_if_newer(journal);
        }
    }

    pub fn clear_sync(&self) {
        if let Ok(mut guard) = self.tx.lock()
            && guard.take().is_some()
        {
            let _ = self.writer.clear();
        }
    }
}
