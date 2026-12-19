//! Store just today's signed word delta. An open tab starts at its current
//! word count, so switching documents and reopening files never add words.
use super::*;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;

const HISTORY_DAYS: usize = 30;

#[derive(Default)]
pub(in crate::desktop::workbench) struct Counts {
    tabs: HashMap<usize, i64>,
    dirty: HashSet<usize>,
    day: String,
    pending: i64,
    last: Option<Instant>,
    pub(super) today: Option<i64>,
    history: Vec<(String, i64)>,
    history_loaded: bool,
}

fn load_history(dir: &Path) -> Vec<(String, i64)> {
    let path = dir.join("writing-history.json");
    let Ok(bytes) = fs::read(&path) else {
        return Vec::new();
    };
    serde_json::from_slice::<BTreeMap<String, i64>>(&bytes)
        .map(|map| map.into_iter().collect())
        .unwrap_or_default()
}

fn update_history(dir: &Path, day: &str, total: i64) -> io::Result<Vec<(String, i64)>> {
    let path = dir.join("writing-history.json");
    let mut map: BTreeMap<String, i64> = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e),
    };
    map.insert(day.to_string(), total);
    while map.len() > HISTORY_DAYS {
        let Some(oldest) = map.keys().next().cloned() else {
            break;
        };
        map.remove(&oldest);
    }
    let json = serde_json::to_vec_pretty(&map).map_err(io::Error::other)?;
    crate::storage::write_atomic_bytes(&path, &json).map_err(io::Error::other)?;
    Ok(map.into_iter().collect())
}

fn update_daily_with_history(
    dir: &Path,
    day: &str,
    delta: i64,
) -> io::Result<(i64, Vec<(String, i64)>)> {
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
    let history = if delta != 0 || !dir.join("writing-history.json").exists() {
        update_history(dir, day, total)?
    } else {
        let existing = load_history(dir);
        if existing.iter().any(|(d, _)| d == day) {
            existing
        } else {
            update_history(dir, day, total)?
        }
    };
    Ok((total, history))
}

#[cfg(test)]
fn update_daily(dir: &Path, day: &str, delta: i64) -> io::Result<i64> {
    update_daily_with_history(dir, day, delta).map(|(total, _)| total)
}

impl Counts {
    pub(in crate::desktop::workbench) fn start(&mut self, id: usize, v: &Writer) {
        self.tabs.insert(id, v.editor.document.net_words());
    }

    pub(in crate::desktop::workbench) fn changed(&mut self, id: usize) {
        self.dirty.insert(id);
    }

    pub(in crate::desktop::workbench) fn ensure_history_loaded(
        &mut self,
        dir: &Path,
        preview: bool,
    ) {
        if self.history_loaded || preview {
            return;
        }
        self.history_loaded = true;
        let today_str = if self.day.is_empty() {
            chrono::Local::now().format("%Y-%m-%d").to_string()
        } else {
            self.day.clone()
        };
        if let Ok((total, hist)) = update_daily_with_history(dir, &today_str, 0) {
            if self.today.is_none() {
                self.today = Some(total);
            }
            if self.day.is_empty() {
                self.day = today_str;
            }
            self.history = hist;
        } else {
            self.history = load_history(dir);
        }
    }

    pub(in crate::desktop::workbench) fn today_words(&self) -> i64 {
        self.today.unwrap_or_default().saturating_add(self.pending)
    }

    pub(super) fn recent_days(&self, limit: usize) -> Vec<(String, i64)> {
        let mut map: BTreeMap<String, i64> = self.history.iter().cloned().collect();
        if !self.day.is_empty() {
            map.insert(self.day.clone(), self.today_words());
        }
        map.into_iter().rev().take(limit).collect()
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
        if preview {
            self.today = Some(self.today.unwrap_or_default().saturating_add(self.pending));
            self.pending = 0;
        } else if let Ok((total, hist)) = update_daily_with_history(dir, &self.day, self.pending) {
            self.today = Some(total);
            self.history = hist;
            self.history_loaded = true;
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

    #[test]
    fn writing_history_prunes_to_thirty_days() {
        let d = tempfile::tempdir().unwrap();
        for day_num in 1..=35 {
            let day = format!("2026-05-{day_num:02}");
            let _ = update_daily_with_history(d.path(), &day, day_num as i64).unwrap();
        }
        let hist = load_history(d.path());
        assert_eq!(hist.len(), 30);
        assert_eq!(hist.first().unwrap().0, "2026-05-06");
        assert_eq!(hist.last().unwrap().0, "2026-05-35");
        assert_eq!(hist.last().unwrap().1, 35);
    }
}
