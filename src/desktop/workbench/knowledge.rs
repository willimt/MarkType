//! Workspace tools share one transient dialog. Only the navigation history
//! survives closing it. Workers own immutable text snapshots, never entities.

use super::*;
use gpui_kit::UniformListScrollHandle;
use std::ops::Range;
use std::sync::Arc;

mod dock;
mod history;
mod links;
mod panel;
mod rename;
mod search;

pub(super) use dock::SidePanelTab;
use history::History;
pub(super) use history::Landing;

fn label<T>(english: bool, en: T, zh: T) -> T {
    if english { en } else { zh }
}

#[derive(Default)]
pub(super) struct Knowledge {
    history: History,
    panel: Option<Panel>,
    last_search: Option<(String, bool, bool)>,
    pub(super) dock_tab: SidePanelTab,
    dock: dock::Dock,
}

impl Knowledge {
    pub(super) fn input_focused(&self, window: &Window, cx: &App) -> bool {
        self.panel.as_ref().is_some_and(|p| {
            !p.committing
                && !matches!(p.page, Page::Ambiguous { .. })
                && p.input.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|p| p.input.read(cx).is_composing())
    }
    pub(super) fn is_committing(&self) -> bool {
        self.panel.as_ref().is_some_and(|p| p.committing)
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Page {
    Search {
        case: bool,
        regex: bool,
    },
    Links {
        outgoing: bool,
    },
    Rename,
    Ambiguous {
        target: String,
        fragment: Option<String>,
        candidates: Vec<PathBuf>,
    },
}

struct Panel {
    page: Page,
    input: Entity<InputState>,
    workspace: Arc<Workspace>,
    job: Option<Arc<()>>,
    result: Option<Result<Output, String>>,
    committing: bool,
    selected: usize,
    expanded_rename: HashSet<usize>,
    scroll: UniformListScrollHandle,
}

enum Output {
    Results(search::Results),
    Rename(rename::Plan),
}

struct Opened {
    id: usize,
    title: String,
    path: Option<PathBuf>,
    sha: Option<String>,
    revision: u64,
    blocked: bool,
    /// Read unmodified file-backed documents on the worker. Capture the
    /// active buffer and all unsaved text once per dialog, not per keystroke.
    buffer: Option<Arc<str>>,
}

struct Workspace {
    root: Option<PathBuf>,
    active: usize,
    open: Vec<Opened>,
    en: bool,
}

impl Workspace {
    fn capture(wb: &Workbench, cx: &App) -> Self {
        let active = wb.tabs[wb.active_tab].id;
        let open = wb
            .tabs
            .iter()
            .filter_map(|tab| {
                let dirty = tab.is_dirty(cx);
                if tab.is_initial_welcome && !dirty && tab.id != active {
                    return None;
                }
                let writer = tab.writer.read(cx);
                let doc = &writer.editor.document;
                Some(Opened {
                    id: tab.id,
                    title: tab.title.clone(),
                    path: tab.path.clone(),
                    sha: tab.file.as_ref().map(|f| f.sha256_hex.clone()),
                    revision: doc.revision(),
                    blocked: dirty
                        || tab.conflict
                        || writer.read_only
                        || writer.prose.preedit().is_some()
                        || writer.editor.marked_range().is_some(),
                    buffer: (dirty || tab.path.is_none() || tab.id == active)
                        .then(|| doc.snapshot().source),
                })
            })
            .collect();
        Self {
            root: wb.folder_root.clone(),
            active,
            open,
            en: wb.prefs.language.is_english(),
        }
    }

    fn current(&self) -> &Opened {
        self.open
            .iter()
            .find(|tab| tab.id == self.active)
            .expect("the active tab is always included in the workspace snapshot")
    }

    fn scan(&self, cancelled: &impl Fn() -> bool) -> crate::storage::WorkspaceScan {
        self.root.as_ref().map_or_else(Default::default, |root| {
            crate::storage::scan_workspace(root, cancelled)
        })
    }

    fn short_path(&self, path: &Path) -> String {
        let relative = self
            .root
            .as_ref()
            .and_then(|root| path.strip_prefix(root).ok());
        display_path(relative.unwrap_or(path))
    }
}

impl Workbench {
    pub(super) fn open_workspace_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (case, regex) = self
            .knowledge
            .last_search
            .as_ref()
            .map_or((false, false), |&(_, c, r)| (c, r));
        self.open_knowledge(Page::Search { case, regex }, window, cx);
    }

    pub(super) fn open_backlinks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_knowledge(Page::Links { outgoing: false }, window, cx);
    }

    pub(super) fn open_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_knowledge(Page::Rename, window, cx);
    }

    pub(in crate::desktop::workbench) fn open_ambiguous_links(
        &mut self,
        target: &str,
        fragment: Option<String>,
        candidates: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.knowledge.is_committing() || self.save_prompt_open || self.tabs.is_empty() {
            return;
        }
        self.open_knowledge(
            Page::Ambiguous {
                target: target.to_owned(),
                fragment,
                candidates,
            },
            window,
            cx,
        );
    }

    fn open_knowledge(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.open_knowledge_with_query(page, None, window, cx);
    }

    fn open_knowledge_with_query(
        &mut self,
        page: Page,
        query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.knowledge.is_committing() || self.save_prompt_open || self.tabs.is_empty() {
            return;
        }
        let en = self.prefs.language.is_english();
        let tab = &self.tabs[self.active_tab];
        let (hint, value) = match &page {
            Page::Search { .. } => {
                let writer = tab.writer.read(cx);
                let len = if writer.uses_prose_canvas() {
                    let s = writer.prose.selection();
                    s.head().abs_diff(s.anchor())
                } else {
                    writer.editor.document.selection().range().len()
                };
                let text = (1..=512)
                    .contains(&len)
                    .then(|| writer.selected_plain_text())
                    .filter(|s| s.len() <= 512 && !s.contains(['\r', '\n']))
                    .or_else(|| {
                        self.knowledge
                            .last_search
                            .as_ref()
                            .map(|(q, _, _)| q.clone())
                    })
                    .unwrap_or_default();
                (label(en, "Search document text", "搜索文稿内容"), text)
            }
            Page::Links { .. } => {
                if tab.path.is_none() {
                    self.show_toast(FeedbackTone::Info, search::unsaved_links_message(en), cx);
                    return;
                }
                (
                    label(en, "Filter by file or text", "按文件或内容筛选"),
                    String::new(),
                )
            }
            Page::Rename => {
                let Some(path) = tab.path.as_ref().filter(|path| {
                    links::markdown(path)
                        && self
                            .folder_root
                            .as_ref()
                            .is_some_and(|root| links::key(path).starts_with(links::key(root)))
                }) else {
                    self.show_toast(
                        FeedbackTone::Info,
                        label(
                            en,
                            "Open a saved Markdown document in its workspace first.",
                            "请先打开工作区，并选中其中已保存的 Markdown 文稿。",
                        ),
                        cx,
                    );
                    return;
                };
                let blocked = if self.preview {
                    Some(label(
                        en,
                        "Open the workspace in a regular window to rename files.",
                        "预览窗口不能改名。请在普通窗口打开工作区。",
                    ))
                } else if tab.conflict {
                    Some(label(
                        en,
                        "Resolve the file conflict before renaming.",
                        "请先解决文件冲突，再重命名。",
                    ))
                } else if tab.writer.read(cx).read_only {
                    Some(label(
                        en,
                        "Leave reading mode before renaming this file.",
                        "请先退出只读模式，再重命名。",
                    ))
                } else if tab.is_dirty(cx) {
                    Some(label(
                        en,
                        "Save your changes before renaming.",
                        "请先保存当前文稿，再重命名。",
                    ))
                } else {
                    None
                };
                if let Some(message) = blocked {
                    self.show_toast(FeedbackTone::Warning, message, cx);
                    return;
                }
                let initial = self
                    .folder_root
                    .as_deref()
                    .and_then(|root| {
                        path.with_extension("")
                            .strip_prefix(root)
                            .ok()
                            .map(Path::to_path_buf)
                    })
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| {
                        path.file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    });
                (
                    label(en, "Filename or subfolder/name", "新文件名或 目录/文件名"),
                    initial,
                )
            }
            Page::Ambiguous { .. } => ("", String::new()),
        };
        self.pending_open = None;
        let is_ambiguous = matches!(page, Page::Ambiguous { .. });
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(query.unwrap_or(value))
        });
        cx.subscribe_in(&input, window, |wb, input, event: &InputEvent, w, cx| {
            if wb.overlay == OverlayKind::Knowledge
                && let Some(panel) = &wb.knowledge.panel
                && !panel.committing
                && &panel.input == input
            {
                match event {
                    InputEvent::Change => wb.schedule_knowledge(true, cx),
                    InputEvent::PressEnter { .. } if panel.page != Page::Rename => {
                        wb.open_knowledge_hit(panel.selected, w, cx);
                    }
                    _ => {}
                }
            }
        })
        .detach();
        self.overlay = OverlayKind::Knowledge;
        if is_ambiguous {
            window.focus(&self.wb_focus, cx);
        } else {
            Self::focus_input(&input, window, cx);
            if !input.read(cx).value().is_empty() {
                input.update(cx, |input, cx| input.select_all(window, cx));
            }
        }
        self.knowledge.panel = Some(Panel {
            page,
            input,
            workspace: Arc::new(Workspace::capture(self, cx)),
            job: None,
            result: None,
            committing: false,
            selected: 0,
            expanded_rename: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
        });
        self.schedule_knowledge(false, cx);
    }

    fn schedule_knowledge(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let Some(panel) = self.knowledge.panel.as_mut().filter(|p| !p.committing) else {
            return;
        };
        let page = panel.page.clone();
        let query = panel.input.read(cx).value().to_string();
        if let Page::Search { case, regex } = &page {
            self.knowledge.last_search = Some((query.clone(), *case, *regex));
        }
        let ws = panel.workspace.clone();
        panel.job = None;
        panel.result = None;
        panel.selected = 0;
        panel.expanded_rename.clear();
        panel.scroll = UniformListScrollHandle::new();
        cx.notify();
        if matches!(page, Page::Ambiguous { .. }) {
            return;
        }
        if matches!(page, Page::Search { .. }) && query.is_empty() {
            return;
        }
        if page == Page::Rename
            && ws.current().path.as_ref().is_some_and(|path| {
                let norm_q = query.trim().replace('\\', "/");
                let no_ext = path.with_extension("");
                let rel_no_ext = ws
                    .root
                    .as_deref()
                    .and_then(|r| no_ext.strip_prefix(r).ok())
                    .map(|p| p.to_string_lossy().replace('\\', "/"));
                path.file_stem().is_some_and(|s| s == norm_q.as_str())
                    || path.file_name().is_some_and(|s| s == norm_q.as_str())
                    || rel_no_ext.as_deref() == Some(norm_q.as_str())
            })
        {
            return;
        }
        let ticket = Arc::new(());
        let current = Arc::downgrade(&ticket);
        panel.job = Some(ticket);
        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(170))
                    .await;
            }
            if current.strong_count() == 0 {
                return;
            }
            let worker = current.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let cancelled = || worker.strong_count() == 0;
                    match page {
                        Page::Rename => {
                            rename::preview(&ws, &query, &cancelled).map(Output::Rename)
                        }
                        _ => search::run(&ws, page, &query, &cancelled).map(Output::Results),
                    }
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                // An exit warning can temporarily cover this dialog. The
                // ticket, not the currently visible overlay, owns the job.
                if current.strong_count() > 0
                    && let Some(panel) = wb.knowledge.panel.as_mut()
                {
                    panel.job = None;
                    panel.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn close_knowledge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay != OverlayKind::Knowledge || self.knowledge.is_committing() {
            return;
        }
        self.knowledge.panel = None;
        self.overlay = OverlayKind::None;
        self.focus_tab(self.active_tab, window, cx);
        cx.notify();
    }
}
