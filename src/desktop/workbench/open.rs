//! Prepare a selected file without blocking the window or retaining its entities.

use super::*;
use std::sync::Arc;

pub(super) const LOADING_NOTICE_DELAY: Duration = Duration::from_millis(150);

pub(super) struct PreparedTab {
    pub(super) title: String,
    pub(super) path: Option<PathBuf>,
    pub(super) file: Option<FileSnapshot>,
    pub(super) saved: SavedText,
    pub(super) document: PreparedDocument,
    pub(super) mode: ViewMode,
    pub(super) recovered: bool,
}

impl PreparedTab {
    pub(super) fn new(args: NewTabArgs) -> Self {
        let NewTabArgs {
            title,
            path,
            file,
            saved_sha256,
            force_crlf,
            content,
            mode,
            recovered,
        } = args;
        let file = file.or_else(|| {
            Some(FileSnapshot {
                path: path.clone()?,
                sha256_hex: saved_sha256?,
                byte_len: 0,
                modified_nanos: 0,
            })
        });
        let content = if force_crlf && !content.contains("\r\n") {
            crate::document::apply_line_ending(&content, crate::document::LineEnding::Crlf)
        } else {
            content
        };
        let saved = SavedText::new(if recovered {
            String::new()
        } else {
            content.clone()
        });
        let mut document = PreparedDocument::new(content);
        if force_crlf {
            document.prose.set_crlf(true);
        }
        Self {
            title,
            path,
            file,
            saved,
            document,
            mode,
            recovered,
        }
    }
}

/// Resolve the requested path at most once, even with many open and recent files.
struct FileIdentity<'a> {
    path: &'a Path,
    resolved: Option<PathBuf>,
}

impl<'a> FileIdentity<'a> {
    fn new(path: &'a Path) -> Self {
        Self {
            path,
            resolved: std::fs::canonicalize(path).ok(),
        }
    }

    fn matches(&self, other: &Path) -> bool {
        if self.path == other {
            return true;
        }
        if let Some(path) = &self.resolved
            && let Ok(other) = std::fs::canonicalize(other)
        {
            return same_workspace_path(path, &other);
        }
        #[cfg(windows)]
        {
            let key = |p: &Path| p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
            key(self.path) == key(other)
        }
        #[cfg(not(windows))]
        false
    }
}

struct OpenRequest {
    path: PathBuf,
    open: Vec<(usize, PathBuf)>,
    recent: Vec<PathBuf>,
    limit_error: Option<String>,
    mode: ViewMode,
}

enum OpenTarget {
    Existing(usize),
    New(Box<PreparedTab>, Vec<PathBuf>),
}

impl OpenRequest {
    fn prepare(mut self, cancelled: impl Fn() -> bool) -> Result<Option<OpenTarget>, String> {
        if cancelled() {
            return Ok(None);
        }
        let target = FileIdentity::new(&self.path);
        for (id, path) in self.open {
            if cancelled() {
                return Ok(None);
            }
            if target.matches(&path) {
                return Ok(Some(OpenTarget::Existing(id)));
            }
        }
        if let Some(error) = self.limit_error {
            return Err(error);
        }
        let loaded = read_markdown_file(&self.path).map_err(|e| e.to_string())?;
        self.recent.retain(|p| !cancelled() && !target.matches(p));
        if cancelled() {
            return Ok(None);
        }
        let title = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Document")
            .to_owned();
        let mut tab = PreparedTab::new(NewTabArgs {
            title,
            path: Some(self.path),
            file: Some(loaded.snapshot),
            saved_sha256: None,
            force_crlf: false,
            content: loaded.text,
            mode: self.mode,
            recovered: false,
        });
        // Drop superseded document trees on the worker.
        if cancelled() {
            return Ok(None);
        }
        tab.document.prepare_summary();
        Ok(Some(OpenTarget::New(Box::new(tab), self.recent)))
    }
}

impl Workbench {
    pub(super) fn same_file_path(a: &Path, b: &Path) -> bool {
        a == b || FileIdentity::new(a).matches(b)
    }

    fn exact_tab(&self, path: &Path) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(path))
    }

    fn replace_for_open(&self, batch: bool, cx: &App) -> Result<bool, String> {
        let replace = self.tabs.get(self.active_tab).is_some_and(|tab| {
            let writer = tab.writer.read(cx);
            let blank = self.tabs.len() == 1
                && tab.path.is_none()
                && (tab.is_initial_welcome || writer.markdown_source().is_empty());
            (blank || (!batch && !self.prefs.multi_tab))
                && !self.tools.pinned.contains(&tab.id)
                && !tab.is_dirty(cx)
                && writer.prose.preedit().is_none()
                && writer.editor.marked_range().is_none()
        });
        if !replace && self.tabs.len() >= MAX_OPEN_TABS {
            return Err(if self.prefs.language.is_english() {
                format!("Maximum {MAX_OPEN_TABS} open tabs reached")
            } else {
                format!("最多支持同时打开 {MAX_OPEN_TABS} 个标签页")
            });
        }
        Ok(replace)
    }

    fn open_request(&self, path: PathBuf, mode: ViewMode, batch: bool, cx: &App) -> OpenRequest {
        OpenRequest {
            path,
            open: self
                .tabs
                .iter()
                .filter_map(|tab| Some((tab.id, tab.path.clone()?)))
                .collect(),
            recent: self.recent_paths.clone(),
            limit_error: self.replace_for_open(batch, cx).err(),
            mode,
        }
    }

    fn finish_open(
        &mut self,
        target: OpenTarget,
        batch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match target {
            OpenTarget::Existing(id) => {
                if let Some(index) = self.tab_index(id) {
                    self.switch_to_tab(index, window, cx);
                }
            }
            OpenTarget::New(tab, recent) => {
                // The user may have edited the active tab while the worker was parsing.
                let replace = self.replace_for_open(batch, cx)?;
                if !batch {
                    self.remember_location(cx);
                }
                if replace {
                    self.remember_closed_tab(self.active_tab, cx);
                    self.tabs.remove(self.active_tab);
                }
                let path = tab.path.clone().expect("file-backed tab");
                self.push_prepared_tab(*tab, window, cx);
                self.recent_paths = recent;
                self.insert_recent(&path, cx);
                self.dirty_since = Some(Instant::now());
                if !Self::is_blocking_overlay(&self.overlay) {
                    self.focus_tab(self.active_tab, window, cx);
                }
            }
        }
        Ok(())
    }

    /// Single-file navigation follows the latest click. A superseded or closed
    /// window must not receive a late tab switch, recent-file update or error.
    pub(super) fn open_selected_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_selected_at(path, knowledge::Landing::Normal, window, cx);
    }

    /// Keep the requested destination on the same cancellation ticket as the
    /// file read. A superseded result must never scroll a different document.
    pub(super) fn open_selected_at(
        &mut self,
        path: PathBuf,
        landing: knowledge::Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self.exact_tab(&path) {
            self.land_in_tab(index, landing, window, cx);
            return;
        }
        let request = self.open_request(path, ViewMode::LivePreview, false, cx);
        let ticket = Arc::new(Instant::now());
        let current = Arc::downgrade(&ticket);
        self.pending_open = Some(ticket);
        // Avoid an extra refresh or a flashing status for ordinary small files.
        let notice = current.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOADING_NOTICE_DELAY).await;
            if notice.strong_count() != 0 {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let worker = current.clone();
            let result = cx
                .background_executor()
                .spawn(async move { request.prepare(|| worker.strong_count() == 0).transpose() })
                .await;
            let Some(result) = result else {
                return;
            };
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |wb, cx| {
                    if current.strong_count() == 0 {
                        return;
                    }
                    wb.pending_open = None;
                    cx.notify();
                    if !wb.can_open_external_paths() {
                        return;
                    }
                    match result {
                        Ok(OpenTarget::Existing(id)) => {
                            if let Some(index) = wb.tab_index(id) {
                                wb.land_in_tab(index, landing, window, cx);
                            }
                        }
                        Ok(new @ OpenTarget::New(..)) => {
                            wb.navigate_to(landing, window, cx, |wb, w, cx| {
                                wb.finish_open(new, false, w, cx)
                            });
                        }
                        Err(err) => {
                            wb.reject_landing(&landing);
                            wb.show_toast(FeedbackTone::Error, err, cx);
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn open_file_in_batch(
        &mut self,
        path: &Path,
        external_readonly: bool,
        batch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.pending_open = None;
        if let Some(index) = self.exact_tab(path) {
            self.switch_to_tab(index, window, cx);
            return Ok(());
        }
        let mode = if external_readonly {
            ViewMode::Reading
        } else {
            ViewMode::LivePreview
        };
        if let Some(target) = self
            .open_request(path.to_owned(), mode, batch, cx)
            .prepare(|| false)?
        {
            self.finish_open(target, batch, window, cx)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(path: PathBuf) -> OpenRequest {
        OpenRequest {
            path,
            open: vec![],
            recent: vec![],
            limit_error: None,
            mode: ViewMode::LivePreview,
        }
    }

    #[test]
    fn background_open_keeps_snapshot_source_and_recent_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("文稿.md");
        let source = "# 标题\r\n\r\n正文🙂\r\n";
        let raw = format!("\u{feff}{source}");
        std::fs::write(&path, &raw).unwrap();
        let mut req = request(path.clone());
        let other = dir.path().join("other.md");
        req.recent = vec![path.clone(), other.clone()];
        let Some(OpenTarget::New(tab, recent)) = std::thread::spawn(move || req.prepare(|| false))
            .join()
            .unwrap()
            .unwrap()
        else {
            panic!("expected a new tab")
        };
        assert_eq!(tab.path, Some(path));
        assert_eq!(recent, [other]);
        assert_eq!(tab.document.source, source);
        assert_eq!(tab.saved.text, source);
        assert_eq!(
            tab.file.unwrap().sha256_hex,
            crate::storage::sha256_hex(raw.as_bytes())
        );
        assert_eq!(tab.document.prose.headings(), [(1, 1, "标题".to_owned())]);
        assert_eq!(tab.document.prose.snapshot_markdown(), source);
    }

    #[test]
    fn path_alias_reuses_the_open_tab_even_at_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let path = dir.path().join("a.md");
        std::fs::write(&path, [0xff]).unwrap();
        let mut req = request(sub.join("..").join("a.md"));
        req.open.push((42, path.clone()));
        req.limit_error = Some("full".to_owned());
        assert!(matches!(
            req.prepare(|| false),
            Ok(Some(OpenTarget::Existing(42)))
        ));
        assert!(matches!(request(path).prepare(|| false), Err(e) if e.contains("UTF-8")));
    }

    #[test]
    fn a_new_click_or_tab_switch_invalidates_old_successes_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let mut pending = Arc::new(Instant::now());
        let first = Arc::downgrade(&pending);
        let second_path = dir.path().join("new.md");
        std::fs::write(&second_path, "New").unwrap();
        pending = Arc::new(Instant::now());
        let second = Arc::downgrade(&pending);
        let missing = request(dir.path().join("missing.md"));
        assert!(matches!(
            missing.prepare(|| first.strong_count() == 0),
            Ok(None)
        ));
        let prepared = request(second_path).prepare(|| second.strong_count() == 0);
        assert!(matches!(prepared, Ok(Some(OpenTarget::New(..)))));
        drop(pending);
        assert_eq!(second.strong_count(), 0);
    }
}
