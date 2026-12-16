//! Serial save operations. A native chooser or conflict dialog owns the
//! continuation, so cancelling either drops all remaining work, including exit.

use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AfterSave {
    Single,
    Close(usize),
    All,
    Exit,
    Update,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SaveQueue {
    remaining: VecDeque<usize>,
    finish: AfterSave,
}

enum SaveStep {
    ChoosePath(usize),
    Conflict(usize),
    Failed(usize, StorageError),
    Complete(AfterSave),
}

impl SaveQueue {
    /// Stop at the first document requiring intervention. An unnamed tab has
    /// no guarded write result until the chooser provides its destination.
    fn advance(
        &mut self,
        mut save_named: impl FnMut(usize) -> Option<Result<(), StorageError>>,
    ) -> SaveStep {
        while let Some(id) = self.remaining.pop_front() {
            match save_named(id) {
                Some(Ok(())) => continue,
                None => return SaveStep::ChoosePath(id),
                Some(Err(StorageError::ExternalConflict(_))) => return SaveStep::Conflict(id),
                Some(Err(err)) => return SaveStep::Failed(id, err),
            }
        }
        SaveStep::Complete(self.finish)
    }
}

impl Workbench {
    pub(super) fn tab_index(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub(super) fn save_tab_at(
        &mut self,
        idx: usize,
        force_save_as: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tabs.get(idx).map(|t| t.id) else {
            return;
        };
        let mut queue = SaveQueue {
            remaining: VecDeque::new(),
            finish: AfterSave::Single,
        };
        if force_save_as {
            self.prompt_save_as(id, queue, window, cx);
        } else {
            queue.remaining.push_back(id);
            self.process_saves(queue, window, cx);
        }
    }

    pub(super) fn save_and_close(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.process_saves(
            SaveQueue {
                remaining: VecDeque::from([id]),
                finish: AfterSave::Close(id),
            },
            window,
            cx,
        );
    }

    pub(super) fn save_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_dirty_tabs(AfterSave::All, window, cx);
    }

    pub(super) fn save_dirty_tabs(
        &mut self,
        finish: AfterSave,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let remaining = self
            .tabs
            .iter()
            .filter(|t| t.is_dirty(cx))
            .map(|t| t.id)
            .collect();
        self.overlay = OverlayKind::None;
        self.process_saves(SaveQueue { remaining, finish }, window, cx);
    }

    pub(super) fn process_saves(
        &mut self,
        mut queue: SaveQueue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.save_prompt_open {
            return;
        }
        cx.notify();
        let announce = queue.finish == AfterSave::Single;
        let next = queue.advance(|tab_id| {
            let idx = self.tab_index(tab_id)?;
            let tab = &self.tabs[idx];
            let path = tab.path.clone()?;
            let raw = tab.writer.update(cx, |v, _| v.snapshot_markdown());
            let text = self.format_content_for_save(raw);
            let prior = if self.preview || !self.prefs.local_history {
                None
            } else if tab.recovered {
                read_markdown_file(&path).ok().map(|d| d.text)
            } else if tab.saved.text != text {
                Some(tab.saved.text.clone())
            } else {
                None
            };
            let result = crate::storage::save_named_document(
                &path,
                &text,
                tab.file.as_ref(),
                &self.draft_images_dir(),
                &tab.writer.read(cx).draft_assets,
            );
            Some(result.map(|snapshot| {
                self.tabs[idx].mark_saved(snapshot, text, cx);
                self.dirty_since = Some(Instant::now());
                if announce {
                    self.saved_notice(&path, cx);
                }
                if let Some(original) = prior {
                    self.archive_original(&path, &original, cx);
                }
            }))
        });
        let finish = match next {
            SaveStep::ChoosePath(tab_id) => {
                self.prompt_save_as(tab_id, queue, window, cx);
                return;
            }
            SaveStep::Conflict(tab_id) => {
                let Some(idx) = self.tab_index(tab_id) else {
                    return;
                };
                self.tabs[idx].conflict = true;
                self.switch_to_tab(idx, window, cx);
                self.overlay = OverlayKind::ConflictDialog {
                    tab_id,
                    pending: queue,
                };
                return;
            }
            SaveStep::Failed(tab_id, err) => {
                let Some(idx) = self.tab_index(tab_id) else {
                    return;
                };
                self.switch_to_tab(idx, window, cx);
                let target = self.tabs[idx].document_identity(cx);
                self.show_toast(FeedbackTone::Error, format!("{target} · {err}"), cx);
                return;
            }
            SaveStep::Complete(finish) => finish,
        };
        match finish {
            AfterSave::Single => {}
            AfterSave::Close(id) => {
                if let Some(idx) = self.tab_index(id)
                    && !self.tabs[idx].is_dirty(cx)
                {
                    self.force_close_tab(idx, window, cx);
                }
            }
            _ if self.tabs.iter().any(|t| t.is_dirty(cx)) => {
                // A tab may have changed while a native chooser was open.
                let msg = if self.prefs.language.is_english() {
                    "There are still unsaved changes"
                } else {
                    "仍有未保存的更改"
                };
                self.show_toast(FeedbackTone::Warning, msg, cx);
            }
            AfterSave::All => {
                let msg = if self.prefs.language.is_english() {
                    "All open documents are up to date"
                } else {
                    "所有已打开文档均无未保存的更改"
                };
                self.show_toast(FeedbackTone::Success, msg, cx);
            }
            AfterSave::Exit => self.quit_with_session(cx),
            AfterSave::Update => {
                self.overlay = OverlayKind::UpdateDialog;
                self.apply_staged_update(false, window, cx);
            }
        }
    }

    fn saved_notice(&mut self, path: &Path, cx: &mut Context<Self>) {
        let path = display_path(path);
        let msg = if self.prefs.language.is_english() {
            format!("Saved {path}")
        } else {
            format!("已保存 {path}")
        };
        self.show_toast(FeedbackTone::Success, msg, cx);
    }

    pub(super) fn prompt_save_as(
        &mut self,
        tab_id: usize,
        pending: SaveQueue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.save_prompt_open {
            return;
        }
        let Some(idx) = self.tab_index(tab_id) else {
            return;
        };
        self.switch_to_tab(idx, window, cx);
        let tab = &self.tabs[idx];
        let start_dir = tab
            .path
            .as_deref()
            .and_then(Path::parent)
            .or(self.folder_root.as_deref())
            .map(Path::to_path_buf)
            .unwrap_or_else(default_user_dir);
        let suggested = tab
            .path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{}.md", tab.title));
        self.save_prompt_open = true;
        let rx = cx.prompt_for_new_path(&start_dir, Some(&suggested));
        let ent = cx.entity();
        cx.spawn_in(window, async move |_, cx| {
            let result = rx.await;
            let _ = cx.update(|window, cx| {
                ent.update(cx, |wb, cx| {
                    wb.save_prompt_open = false;
                    cx.notify();
                    let dest = match result {
                        Ok(Ok(Some(path))) => path,
                        Ok(Ok(None)) => return,
                        Ok(Err(err)) => {
                            wb.show_toast(FeedbackTone::Error, err.to_string(), cx);
                            return;
                        }
                        Err(_) => return,
                    };
                    let Some(idx) = wb.tab_index(tab_id) else {
                        return;
                    };
                    if let Err(err) = wb.commit_save_as(idx, &dest, cx) {
                        wb.show_toast(FeedbackTone::Error, err.to_string(), cx);
                        return;
                    }
                    wb.saved_notice(&dest, cx);
                    wb.process_saves(pending, window, cx);
                });
            });
        })
        .detach();
    }

    fn commit_save_as(
        &mut self,
        idx: usize,
        dest: &Path,
        cx: &mut Context<Self>,
    ) -> Result<(), StorageError> {
        let tab = &self.tabs[idx];
        if self.tabs.iter().any(|other| {
            other.id != tab.id
                && other
                    .path
                    .as_deref()
                    .is_some_and(|p| Self::same_file_path(p, dest))
        }) {
            return Err(StorageError::DestinationExists(dest.to_owned()));
        }
        let raw = tab.writer.update(cx, |v, _| v.snapshot_markdown());
        let content = self.format_content_for_save(raw);
        // The native dialog confirmed only the Markdown file, never its images.
        let prior = (!self.preview && self.prefs.local_history && dest.is_file())
            .then(|| read_markdown_file(dest).ok())
            .flatten();
        let snapshot = crate::storage::save_document_as_in(
            dest,
            &content,
            tab.path.as_deref(),
            &self.draft_images_dir(),
            &tab.writer.read(cx).draft_assets,
            true,
        )?;
        if let Some(original) = prior.filter(|d| d.text != content) {
            self.archive_original(dest, &original.text, cx);
        }
        let tab = &mut self.tabs[idx];
        tab.path = Some(dest.to_owned());
        tab.title = dest
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        tab.mark_saved(snapshot, content, cx);
        self.dirty_since = Some(Instant::now());
        tab.writer.update(cx, |writer, cx| {
            writer.base_dir = dest.parent().map(Path::to_path_buf);
            cx.notify();
        });
        self.record_recent(dest, cx);
        if let Some(root) = self.folder_root.as_deref()
            && dest.starts_with(root)
        {
            self.refresh_folder(cx);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_saves_pause_for_each_draft_and_conflict_before_exit() {
        let mut queue = SaveQueue {
            remaining: VecDeque::from([42, 17, 31, 8, 5, 67]),
            finish: AfterSave::Exit,
        };
        let mut visited = Vec::new();
        let mut try_save = |id| {
            visited.push(id);
            match id {
                17 | 8 => None,
                31 | 5 => Some(Err(StorageError::ExternalConflict("note.md".into()))),
                _ => Some(Ok(())),
            }
        };
        assert!(matches!(
            queue.advance(&mut try_save),
            SaveStep::ChoosePath(17)
        ));
        assert!(matches!(
            queue.advance(&mut try_save),
            SaveStep::Conflict(31)
        ));
        assert!(matches!(
            queue.advance(&mut try_save),
            SaveStep::ChoosePath(8)
        ));
        assert!(matches!(
            queue.advance(&mut try_save),
            SaveStep::Conflict(5)
        ));
        assert!(matches!(
            queue.advance(&mut try_save),
            SaveStep::Complete(AfterSave::Exit)
        ));
        assert_eq!(visited, [42, 17, 31, 8, 5, 67]);
    }

    #[test]
    fn chooser_and_write_error_leave_later_documents_untouched() {
        let mut queue = SaveQueue {
            remaining: VecDeque::from([91, 5, 7]),
            finish: AfterSave::All,
        };
        assert!(matches!(queue.advance(|_| None), SaveStep::ChoosePath(91)));
        assert_eq!(queue.remaining, [5, 7]);
        // Resume once. A failed write stops the batch at the failing document.
        assert!(matches!(
            queue.advance(|_| Some(Err(StorageError::Io("full".into())))),
            SaveStep::Failed(5, _)
        ));
        assert_eq!(queue.remaining, [7]);
    }
}
