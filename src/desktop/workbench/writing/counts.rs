//! Store just today's signed word delta. An open tab starts at its current
//! word count, so switching documents and reopening files never add words.
use super::*;
use std::collections::HashMap;
use std::fs;
use std::io;

#[derive(Default)]
pub(in crate::desktop::workbench) struct Counts {
    tabs: HashMap<usize, i64>,
    dirty: HashSet<usize>,
    day: String,
    pending: i64,
    last: Option<Instant>,
    pub(super) today: Option<i64>,
}

fn update_daily(dir: &Path, day: &str, delta: i64) -> io::Result<i64> {
    fs::create_dir_all(dir)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("writing.lock"))?;
    lock.try_lock().map_err(io::Error::from)?;
    let path = dir.join("writing-count.txt");
    let current = match fs::read_to_string(&path) {
        Ok(value) => value
            .split_once(' ')
            .filter(|(date, _)| *date == day)
            .and_then(|(_, n)| n.parse::<i64>().ok())
            .unwrap_or_default(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e),
    };
    let total = current.saturating_add(delta);
    if delta != 0 {
        crate::storage::write_atomic_bytes(&path, format!("{day} {total}").as_bytes())
            .map_err(io::Error::other)?;
    }
    Ok(total)
}

impl Counts {
    pub(in crate::desktop::workbench) fn start(&mut self, id: usize, v: &Writer) {
        self.tabs.insert(id, v.editor.document.net_words());
    }

    pub(in crate::desktop::workbench) fn changed(&mut self, id: usize) {
        self.dirty.insert(id);
    }

    fn flush(&mut self, dir: &Path, preview: bool, force: bool) {
        if !force
            && (self.pending == 0
                || self
                    .last
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(5)))
        {
            return;
        }
        self.last = Some(Instant::now());
        self.today = if preview {
            Some(self.today.unwrap_or_default().saturating_add(self.pending))
        } else {
            update_daily(dir, &self.day, self.pending).ok()
        };
        if self.today.is_some() {
            self.pending = 0;
        }
    }
}

impl Workbench {
    pub(in crate::desktop::workbench) fn observe_counts(&mut self, force: bool, cx: &App) {
        let counts = &mut self.writing.counts;
        if counts.dirty.is_empty() && !force && counts.pending == 0 {
            return;
        }
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        if counts.day != day {
            if !counts.day.is_empty() && counts.pending != 0 {
                counts.flush(&self.app_data_dir, self.preview, true);
            }
            counts.pending = 0;
            counts.today = None;
            counts.day = day;
        }
        for id in counts.dirty.drain() {
            let Some(tab) = self.tabs.iter().find(|t| t.id == id) else {
                continue;
            };
            let writer = tab.writer.read(cx);
            let Some(last) = counts.tabs.get_mut(&id) else {
                continue;
            };
            let now = writer.editor.document.net_words();
            counts.pending = counts.pending.saturating_add(now - *last);
            *last = now;
        }
        if counts.tabs.len() > self.tabs.len() + 16 {
            counts
                .tabs
                .retain(|id, _| self.tabs.iter().any(|t| t.id == *id));
        }
        counts.flush(&self.app_data_dir, self.preview, force);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn daily_net_resets_and_combines_writers() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(update_daily(d.path(), "2026-05-10", 8).unwrap(), 8);
        assert_eq!(update_daily(d.path(), "2026-05-10", -3).unwrap(), 5);
        assert_eq!(update_daily(d.path(), "2026-05-11", 0).unwrap(), 0);
        assert_eq!(update_daily(d.path(), "2026-05-11", 2).unwrap(), 2);
    }
}
