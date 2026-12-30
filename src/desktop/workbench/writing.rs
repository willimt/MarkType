//! Local writing tools. Template creation and snippet insertion always use
//! the editor's undo stack. Formatting is previewed before changing the text.
use super::*;
use crate::desktop::ui::ButtonScale;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
mod counts;
mod text;

#[derive(Default)]
pub(super) struct Writing {
    tool: Option<Tool>,
    pub(super) counts: counts::Counts,
    form: Option<SnippetForm>,
    snippet_filter: Option<Entity<InputState>>,
    source: Option<(usize, u64, String)>,
    diff: Vec<(bool, String)>,
    typeset_opts: text::TypesetOptions,
    stats: DocumentStats,
    sections: Vec<(u8, String, usize, usize, usize)>,
    error: Option<&'static str>,
}

struct SnippetForm {
    editing_key: Option<String>,
    key: Entity<InputState>,
    value: Entity<TextareaState>,
    confirm: bool,
}

impl Writing {
    pub(super) fn input_focused(&self, w: &Window, cx: &App) -> bool {
        self.form.as_ref().is_some_and(|f| {
            f.key.read(cx).focus_handle(cx).is_focused(w)
                || f.value.read(cx).focus_handle(cx).is_focused(w)
        }) || self
            .snippet_filter
            .as_ref()
            .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(w))
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.form
            .as_ref()
            .is_some_and(|f| f.key.read(cx).is_composing() || f.value.read(cx).is_composing())
            || self
                .snippet_filter
                .as_ref()
                .is_some_and(|i| i.read(cx).is_composing())
    }
    pub(super) fn reset(&mut self) {
        self.form = None;
        self.snippet_filter = None;
        self.source = None;
        self.error = None;
        self.sections.clear();
        self.diff.clear();
        self.tool = None;
    }
}

fn template_content_with_ctx(text: &str, title: &str, filename: &str) -> (String, Option<usize>) {
    let now = chrono::Local::now();
    let expanded = text
        .replace("{{date}}", &now.format("%Y-%m-%d").to_string())
        .replace("{{time}}", &now.format("%H:%M").to_string())
        .replace("{{title}}", title)
        .replace("{{filename}}", filename);
    if let Some(pos) = expanded.find("{{cursor}}") {
        (expanded.replace("{{cursor}}", ""), Some(pos))
    } else {
        (expanded, None)
    }
}

#[cfg(test)]
fn template_content(text: &str) -> String {
    template_content_with_ctx(text, "", "").0
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.chars().count() <= 32
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

fn trigger(prefix: &str) -> Option<(&str, char)> {
    let (idx, delim) = prefix
        .char_indices()
        .rfind(|&(_, ch)| ch == ';' || ch == '；')?;
    let key = &prefix[idx + delim.len_utf8()..];
    valid_key(key).then_some((key, delim))
}

fn intra_line_diff_parts(line: &str, counterpart: &str) -> (String, String, String) {
    let mut prefix_bytes = 0;
    for (a, b) in line.chars().zip(counterpart.chars()) {
        if a != b {
            break;
        }
        prefix_bytes += a.len_utf8();
    }
    let rem_line = &line[prefix_bytes..];
    let rem_other = &counterpart[prefix_bytes..];
    let mut suffix_bytes = 0;
    for (a, b) in rem_line.chars().rev().zip(rem_other.chars().rev()) {
        if a != b {
            break;
        }
        suffix_bytes += a.len_utf8();
    }
    let mid_end = rem_line.len().saturating_sub(suffix_bytes);
    (
        line[..prefix_bytes].to_owned(),
        rem_line[..mid_end].to_owned(),
        rem_line[mid_end..].to_owned(),
    )
}

fn pair_diff_rows(diffs: &[(bool, String)]) -> Vec<(bool, &str, Option<&str>)> {
    let mut rows = Vec::with_capacity(diffs.len());
    let mut i = 0;
    while i < diffs.len() {
        if !diffs[i].0 {
            let del_start = i;
            while i < diffs.len() && !diffs[i].0 {
                i += 1;
            }
            let add_start = i;
            while i < diffs.len() && diffs[i].0 {
                i += 1;
            }
            let del_count = add_start - del_start;
            let add_count = i - add_start;
            let paired = del_count.min(add_count);
            for j in 0..del_count {
                let partner = (j < paired).then(|| diffs[add_start + j].1.as_str());
                rows.push((false, diffs[del_start + j].1.as_str(), partner));
            }
            for j in 0..add_count {
                let partner = (j < paired).then(|| diffs[del_start + j].1.as_str());
                rows.push((true, diffs[add_start + j].1.as_str(), partner));
            }
        } else {
            rows.push((true, diffs[i].1.as_str(), None));
            i += 1;
        }
    }
    rows
}

fn insert(
    v: &mut Writer,
    text: &str,
    remove: &str,
    cursor_offset: Option<usize>,
    w: &mut Window,
    c: &mut Context<Writer>,
) -> bool {
    if v.read_only
        || v.prose.preedit().is_some()
        || v.editor.marked_range().is_some()
        || text.is_empty()
    {
        return false;
    }
    if v.is_prose_mode() {
        let head = v.prose.selection().head();
        if !remove.is_empty() {
            let Some(start) = head.checked_sub(remove.encode_utf16().count()) else {
                return false;
            };
            if v.prose.doc().text_between(start, head, None, None) != remove {
                return false;
            }
            v.prose.set_text_selection(start, head);
        }
        v.prose.close_history();
        // Expanding a URL must replace the abbreviation. The clipboard
        // command normally keeps the selected text as a link label.
        let value = text.trim();
        let is_url = (value.starts_with("https://") || value.starts_with("http://"))
            && !value.contains(char::is_whitespace);
        let changed = if is_url {
            v.prose.paste_plain_text(text)
        } else if let Some(rel) =
            cursor_offset.filter(|&r| r > 0 && r < text.len() && text.is_char_boundary(r))
        {
            let ok = v.prose.paste_text(&text[..rel]);
            if ok {
                let caret = v.prose.selection().from();
                let _ = v.prose.paste_text(&text[rel..]);
                let doc_end = v.prose.doc().content().size();
                let clamped = caret.min(doc_end);
                v.prose.set_text_selection(clamped, clamped);
            }
            ok
        } else {
            v.prose.paste_text(text)
        };
        v.prose.close_history();
        if changed {
            v.after_prose_edit(w, c);
        } else if !remove.is_empty() {
            v.prose.set_text_selection(head, head);
        }
        changed
    } else {
        let mut selection = v.editor.document.selection();
        if !remove.is_empty() {
            let Some(start) = selection.head.checked_sub(remove.len()) else {
                return false;
            };
            if v.markdown_source().get(start..selection.head) != Some(remove) {
                return false;
            }
            selection.anchor = start;
        }
        let ins_start = selection.anchor;
        let changed = v.editor.replace(selection, text).unwrap_or_default();
        if changed {
            if let Some(rel) = cursor_offset {
                let target = ins_start + rel.min(text.len());
                let _ = v
                    .editor
                    .select(crate::mv_core::document::Selection::caret(target));
            }
            v.caret_placed = true;
            v.changed(w, c);
        }
        changed
    }
}

impl Workbench {
    fn tab_template_ctx(&self) -> (String, String) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return (String::new(), String::new());
        };
        let filename = tab
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        let title = if !tab.title.is_empty() {
            tab.title.clone()
        } else {
            tab.path
                .as_ref()
                .and_then(|p| p.file_stem())
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_owned()
        };
        (title, filename)
    }

    pub(super) fn expand_snippet(&mut self, w: &mut Window, c: &mut Context<Self>) -> bool {
        if self.prefs.snippets.is_empty() || self.save_prompt_open {
            return false;
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return false;
        };
        let v = tab.writer.read(c);
        if !v.focus_handle_clone().is_focused(w)
            || v.input_blocked
            || v.read_only
            || v.table_context()
        {
            return false;
        }
        let found = if v.is_prose_mode() {
            let sel = v.prose.selection();
            if !sel.empty() || v.prose.in_code_block() || v.prose.is_mark_active("code") {
                return false;
            }
            let Ok(pos) = v.prose.doc().resolve(sel.head()) else {
                return false;
            };
            let prefix = pos
                .parent()
                .text_between(0, pos.parent_offset, None, Some("\u{fffc}"));
            trigger(&prefix).map(|(k, delim)| (k.to_owned(), delim))
        } else {
            let sel = v.editor.document.selection();
            if sel.head != sel.anchor
                || v.editor
                    .projection()
                    .syntax
                    .codes
                    .iter()
                    .any(|b| b.full.contains(&sel.head))
            {
                return false;
            }
            trigger(&v.markdown_source()[..sel.head]).map(|(k, delim)| (k.to_owned(), delim))
        };
        let Some((key, delim)) = found else {
            return false;
        };
        let Some(raw) = self.prefs.snippets.get(&key).cloned() else {
            return false;
        };
        let (title, filename) = self.tab_template_ctx();
        let (expanded, cursor_offset) = template_content_with_ctx(&raw, &title, &filename);
        let remove = format!("{delim}{key}");
        tab.writer
            .update(c, |v, c| insert(v, &expanded, &remove, cursor_offset, w, c))
    }

    fn new_from(&mut self, body: &str, w: &mut Window, c: &mut Context<Self>) {
        let prev = self.next_tab_id;
        let (title, filename) = self.tab_template_ctx();
        let (expanded, _) = template_content_with_ctx(body, &title, &filename);
        self.close_tools(w, c);
        self.new_document(w, c);
        if self.next_tab_id != prev {
            self.apply_tool_edit(expanded, w, c);
        }
    }

    fn snippet_form(&mut self, key: String, w: &mut Window, c: &mut Context<Self>) {
        let editing_key =
            (!key.is_empty() && self.prefs.snippets.contains_key(&key)).then(|| key.clone());
        let body = self.prefs.snippets.get(&key).cloned().unwrap_or_default();
        let hint = self.tool_text("缩写，如 note", "Abbreviation, e.g. note");
        let placeholder = self.tool_text("输入要插入的 Markdown", "Enter Markdown to insert");
        let key = c.new(|c| InputState::new(w, c).default_value(key).placeholder(hint));
        let value = c.new(|c| {
            TextareaState::new(w, c)
                .rows(5)
                .default_value(body)
                .placeholder(placeholder)
        });
        c.subscribe(&key, |wb, field, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change)
                && let Some(form) = &mut wb.writing.form
                && form.key == field
            {
                form.confirm = false;
                wb.writing.error = None;
                c.notify();
            }
        })
        .detach();
        key.read(c).focus_handle(c).focus(w, c);
        self.writing.form = Some(SnippetForm {
            editing_key,
            key,
            value,
            confirm: false,
        });
        self.writing.error = None;
        c.notify();
    }

    fn save_snippet(&mut self, remove: bool, w: &mut Window, c: &mut Context<Self>) {
        let Some(form) = self.writing.form.as_ref() else {
            return;
        };
        let key = form.key.read(c).value().trim().to_owned();
        let editing_key = form.editing_key.clone();
        let text = form.value.read(c).value().to_string();
        if remove {
            let target = editing_key
                .filter(|k| self.prefs.snippets.contains_key(k))
                .unwrap_or(key);
            if !self.prefs.snippets.contains_key(&target) {
                return;
            }
            if !form.confirm {
                self.writing.form.as_mut().unwrap().confirm = true;
                c.notify();
                return;
            }
            self.prefs.snippets.remove(&target);
            self.snippet_form(String::new(), w, c);
        } else if !valid_key(&key)
            || text.trim().is_empty()
            || text.len() > 65536
            || (self.prefs.snippets.len() >= 500
                && !self.prefs.snippets.contains_key(&key)
                && editing_key.is_none())
        {
            self.writing.error = Some(self.tool_text(
                "缩写限 1–32 个字母、汉字、数字、连字符或下划线。正文限 1–65536 字节，最多 500 项。",
                "Use a 1–32 character name with letters, digits, _ or -. Enter up to 64 KiB, 500 snippets maximum.",
            ));
            c.notify();
            return;
        } else {
            if let Some(old_key) = editing_key
                && old_key != key
            {
                self.prefs.snippets.remove(&old_key);
            }
            self.prefs.snippets.insert(key.clone(), text);
            self.writing.error = None;
            let form_mut = self.writing.form.as_mut().unwrap();
            form_mut.editing_key = Some(key);
            form_mut.confirm = false;
        }
        self.persist_prefs();
        if self.prefs_error.is_some() {
            self.writing.error = Some(self.tool_text(
                "设置写入失败，当前仅在本窗口生效",
                "Could not save settings. These changes apply to this window only.",
            ));
        }
        c.notify();
    }

    fn refresh_typeset_diff(&mut self, cx: &App) {
        self.writing.diff.clear();
        self.writing.source = None;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let v = tab.writer.read(cx);
            let s = v.markdown_source();
            let next = text::typeset_with_options(s, self.writing.typeset_opts);
            if next != s {
                self.writing.diff = super::revisions::differences(s, &next);
                self.writing.source = Some((tab.id, v.editor.document.revision(), next));
            }
        }
    }

    pub(super) fn open_writing(&mut self, tool: Tool, w: &mut Window, c: &mut Context<Self>) {
        self.writing.reset();
        self.writing.tool = Some(tool);
        self.overlay = OverlayKind::Writing;
        match tool {
            Tool::Snippet => {
                let filter_hint = self.tool_text("过滤缩写或正文…", "Filter snippets…");
                let filter = c.new(|c| InputState::new(w, c).placeholder(filter_hint));
                c.subscribe(&filter, |wb, _, event: &InputEvent, c| {
                    if matches!(event, InputEvent::Change) {
                        c.notify();
                    }
                    let _ = wb;
                })
                .detach();
                self.writing.snippet_filter = Some(filter);
                self.snippet_form(String::new(), w, c);
            }
            Tool::Stats => {
                self.observe_counts(true, c);
                self.writing
                    .counts
                    .ensure_history_loaded(&self.app_data_dir, self.preview);
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let v = tab.writer.read(c);
                    self.writing.stats =
                        crate::mv_core::document::count_document_stats(v.markdown_source());
                    self.writing.sections = text::sections_with_offsets(v.markdown_source());
                }
            }
            Tool::Typeset => self.refresh_typeset_diff(c),
            _ => {}
        }
        c.notify();
    }

    fn accept_typeset(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let Some((id, revision, next)) = self.writing.source.take() else {
            return;
        };
        self.close_tools(w, c);
        if !self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.id == id && t.writer.read(c).editor.document.revision() == revision)
            || !self.apply_tool_edit(next, w, c)
        {
            self.show_toast(
                FeedbackTone::Warning,
                self.tool_text(
                    "文稿已变化或暂时不可编辑，请重新预览",
                    "The document changed or is locked. Preview it again.",
                ),
                c,
            );
        }
    }

    pub(super) fn render_writing(
        &self,
        pal: Palette,
        _w: &mut Window,
        c: &Context<Self>,
    ) -> UiDialog {
        use Tool::*;
        let lang = |zh, en| self.tool_text(zh, en);
        let tool = self.writing.tool.unwrap_or(Stats);
        let state = &self.writing;
        let tab = self.tabs.get(self.active_tab).map(|t| t.writer.read(c));
        let editable = tab.is_some_and(|v| !v.read_only);
        let title = match tool {
            Template => lang("从模板新建", "New from template"),
            Snippet => lang("文本片段", "Snippets"),
            Typeset => lang("中英文排版", "CJK typography"),
            Table => lang("表格与排序", "Table and sort"),
            Paste => lang("智能粘贴", "Smart paste"),
            _ => lang("写作统计", "Writing statistics"),
        };
        let host = c.entity();
        let mut d = UiDialog::new("writing", title, pal)
            .width(680.)
            .on_dismiss(move |w, c| host.update(c, |wb, c| wb.close_tools(w, c)))
            .footer_action(
                UiButton::new("writing-close", lang("关闭", "Close"), pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(c.listener(|wb, _, w, c| wb.close_tools(w, c))),
            );
        let hint = |s: &'static str| div().text_color(rgb(pal.muted)).text_size(px(13.)).child(s);
        match tool {
            Template => {
                let mut list = div()
                    .id("templates")
                    .max_h(px(360.))
                    .flex()
                    .flex_col()
                    .gap(px(4.));
                list = list.child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(pal.muted))
                        .pb(px(2.))
                        .child(lang("内置文稿模板", "Starter templates")),
                );
                for i in 0..4 {
                    let (name, md) = text::starter(i, self.prefs.language.is_english());
                    let desc = md
                        .lines()
                        .filter_map(|s| s.strip_prefix("## "))
                        .collect::<Vec<_>>()
                        .join("  ·  ");
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .py(px(5.))
                            .child(
                                UiButton::new(("new-tpl", i), name, pal)
                                    .tone(ButtonTone::Secondary)
                                    .on_click(c.listener(move |wb, _, w, c| wb.new_from(md, w, c))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(rgb(pal.muted))
                                    .child(desc),
                            ),
                    );
                }
                if !self.prefs.snippets.is_empty() {
                    list = list.child(
                        div()
                            .pt(px(10.))
                            .pb(px(2.))
                            .border_t_1()
                            .border_color(Palette::hsla_alpha(pal.border, 0.5))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(pal.muted))
                            .child(lang("已保存片段", "Saved snippets")),
                    );
                    for (i, (key, body)) in self.prefs.snippets.iter().enumerate() {
                        let body_owned = body.clone();
                        let preview = body
                            .lines()
                            .find(|l| !l.trim().is_empty())
                            .unwrap_or("")
                            .trim()
                            .chars()
                            .take(64)
                            .collect::<String>();
                        list = list.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .py(px(4.))
                                .child(
                                    UiButton::new(("new-custom", i), key.clone(), pal)
                                        .scale(ButtonScale::Sm)
                                        .on_click(c.listener(move |wb, _, w, c| {
                                            wb.new_from(&body_owned, w, c)
                                        })),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(rgb(pal.muted))
                                        .child(preview),
                                ),
                        );
                    }
                }
                d = d
                    .child(hint(lang(
                        "从模板创建未保存草稿，支持 {{date}}、{{time}}、{{title}}、{{filename}}。在「文本片段」中可管理快捷片段。",
                        "Create an unsaved draft with {{date}}, {{time}}, {{title}}, {{filename}}.",
                    )))
                    .child(list.overflow_y_scrollbar());
            }
            Snippet => {
                let Some(f) = state.form.as_ref() else {
                    return d;
                };
                let filter_q = state
                    .snippet_filter
                    .as_ref()
                    .map(|i| i.read(c).value().trim().to_lowercase())
                    .unwrap_or_default();
                let mut chip_box = div().flex().flex_wrap().gap(px(5.)).p(px(2.));
                let mut matched = 0usize;
                for (i, (key, body)) in self.prefs.snippets.iter().enumerate() {
                    if !filter_q.is_empty()
                        && !key.to_lowercase().contains(&filter_q)
                        && !body.to_lowercase().contains(&filter_q)
                    {
                        continue;
                    }
                    matched += 1;
                    let k = key.clone();
                    let active = f.editing_key.as_deref() == Some(key.as_str());
                    chip_box = chip_box.child(
                        UiButton::new(("snippet", i), format!(";{key}"), pal)
                            .scale(ButtonScale::Sm)
                            .tone(if active {
                                ButtonTone::Primary
                            } else {
                                ButtonTone::Secondary
                            })
                            .on_click(
                                c.listener(move |wb, _, w, c| wb.snippet_form(k.clone(), w, c)),
                            ),
                    );
                }
                if matched == 0 && !self.prefs.snippets.is_empty() {
                    chip_box =
                        chip_box.child(hint(lang("没有匹配的文本片段", "No matching snippets")));
                }
                let list = div()
                    .id("snip-list")
                    .max_h(px(160.))
                    .child(chip_box)
                    .overflow_y_scrollbar();
                let typed_key = f.key.read(c).value().trim().to_owned();
                let existing = f
                    .editing_key
                    .as_deref()
                    .is_some_and(|k| self.prefs.snippets.contains_key(k))
                    || self.prefs.snippets.contains_key(&typed_key);
                d = d
                    .child(hint(lang(
                        "输入 ;缩写 或 ；缩写 后按 Tab 展开。支持 {{date}}、{{time}}、{{title}}、{{filename}} 与 {{cursor}}。",
                        "Type ;name or ；name then Tab. Supports {{date}}, {{time}}, {{title}}, {{filename}}, and {{cursor}}.",
                    )))
                    .when_some(state.snippet_filter.as_ref(), |dlg, filter| {
                        dlg.child(UiTextField::new(filter).small().search())
                    })
                    .child(list)
                    .child(UiTextField::new(&f.key))
                    .child(Textarea::new(&f.value))
                    .footer_action(
                        UiButton::new(
                            "remove-snip",
                            if f.confirm {
                                lang("确认删除", "Confirm removal")
                            } else {
                                lang("删除", "Delete")
                            },
                            pal,
                        )
                        .tone(ButtonTone::Danger)
                        .disabled(!existing)
                        .on_click(c.listener(|wb, _, w, c| wb.save_snippet(true, w, c))),
                    )
                    .footer_action(
                        UiButton::new(
                            "store-snip",
                            if existing {
                                lang("更新片段", "Update")
                            } else {
                                lang("保存片段", "Save")
                            },
                            pal,
                        )
                        .on_click(c.listener(|wb, _, w, c| wb.save_snippet(false, w, c))),
                    )
                    .footer_action(
                        UiButton::new("insert-snip", lang("插入正文", "Insert"), pal)
                            .disabled(!editable)
                            .tone(ButtonTone::Primary)
                            .on_click(c.listener(|wb, _, w, c| {
                                let Some(form) = &wb.writing.form else {
                                    return;
                                };
                                let raw = form.value.read(c).value().to_string();
                                let (title, filename) = wb.tab_template_ctx();
                                let (expanded, cursor_offset) =
                                    template_content_with_ctx(&raw, &title, &filename);
                                if expanded.trim().is_empty() {
                                    return;
                                }
                                if wb.tabs.get(wb.active_tab).is_some_and(|tab| {
                                    tab.writer.update(c, |v, c| {
                                        insert(v, &expanded, "", cursor_offset, w, c)
                                    })
                                }) {
                                    wb.close_tools(w, c);
                                }
                            })),
                    );
            }
            Table => {
                let active = tab.is_some_and(|v| v.table_context());
                d=d.child(hint(lang("将光标放在目标列。排序保留表头，同值行保持原顺序，空白置底。","Place the caret in a column. Sorting keeps headers and tied rows in place, blanks last.")));
                let actions = [
                    lang("下方插行", "Row below"),
                    lang("上方插行", "Row above"),
                    lang("删除行", "Delete row"),
                    lang("右侧插列", "Column right"),
                    lang("左侧插列", "Column left"),
                    lang("删除列", "Delete column"),
                    lang("左对齐", "Align left"),
                    lang("居中", "Center"),
                    lang("右对齐", "Align right"),
                    lang("升序排列", "Ascending"),
                    lang("降序排列", "Descending"),
                ];
                for (group, range) in [(0, 0..3), (1, 3..6), (2, 6..9), (3, 9..11), (4, 11..12)] {
                    let mut row = div().flex().flex_wrap().gap(px(8.));
                    for op in range {
                        let new = group == 4;
                        let label = actions
                            .get(op)
                            .copied()
                            .unwrap_or(lang("插入表格", "Insert table"));
                        row = row.child(
                            UiButton::new(("table-op", op), label, pal)
                                .disabled(!editable || (!new && !active))
                                .tone(if group == 3 {
                                    ButtonTone::Primary
                                } else {
                                    ButtonTone::Secondary
                                })
                                .on_click(c.listener(move |wb, _, w, c| {
                                    wb.close_tools(w, c);
                                    if let Some(t) = wb.tabs.get(wb.active_tab) {
                                        t.writer.update(c, |v, c| {
                                            v.block(
                                                if new {
                                                    10
                                                } else {
                                                    crate::desktop::writer::BLOCKS.len() + op
                                                },
                                                w,
                                                c,
                                            )
                                        });
                                    }
                                })),
                        );
                    }
                    d = d.child(row);
                }
            }
            Typeset => {
                let opts = state.typeset_opts;
                d = d
                    .child(hint(lang(
                        "调整汉字与英文、数字间的空格和部分中文标点，跳过代码、公式、链接和表格。",
                        "Adjust spacing and punctuation around Chinese text. Skip code, math, links and tables.",
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(
                                UiButton::new(
                                    "ts-opt-space",
                                    lang(
                                        if opts.space_cjk_latin {
                                            "✓ 中英文空格"
                                        } else {
                                            "中英文空格"
                                        },
                                        if opts.space_cjk_latin {
                                            "✓ CJK–Latin spacing"
                                        } else {
                                            "CJK–Latin spacing"
                                        },
                                    ),
                                    pal,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(if opts.space_cjk_latin {
                                    ButtonTone::Primary
                                } else {
                                    ButtonTone::Secondary
                                })
                                .on_click(c.listener(|wb, _, _, c| {
                                    wb.writing.typeset_opts.space_cjk_latin =
                                        !wb.writing.typeset_opts.space_cjk_latin;
                                    wb.refresh_typeset_diff(c);
                                    c.notify();
                                })),
                            )
                            .child(
                                UiButton::new(
                                    "ts-opt-punct",
                                    lang(
                                        if opts.fullwidth_punctuation {
                                            "✓ 全角标点转换"
                                        } else {
                                            "全角标点转换"
                                        },
                                        if opts.fullwidth_punctuation {
                                            "✓ Full-width punctuation"
                                        } else {
                                            "Full-width punctuation"
                                        },
                                    ),
                                    pal,
                                )
                                .scale(ButtonScale::Sm)
                                .tone(if opts.fullwidth_punctuation {
                                    ButtonTone::Primary
                                } else {
                                    ButtonTone::Secondary
                                })
                                .on_click(c.listener(|wb, _, _, c| {
                                    wb.writing.typeset_opts.fullwidth_punctuation =
                                        !wb.writing.typeset_opts.fullwidth_punctuation;
                                    wb.refresh_typeset_diff(c);
                                    c.notify();
                                })),
                            ),
                    );
                if state.source.is_some() {
                    let mut preview = div()
                        .id("typeset-preview")
                        .max_h(px(300.))
                        .text_size(px(13.))
                        .flex()
                        .flex_col()
                        .gap(px(2.));
                    for (add, line, partner) in pair_diff_rows(&state.diff) {
                        let line_tone = if add { pal.success } else { pal.danger };
                        let marker = if add { "+ " } else { "− " };
                        let row_bg = Palette::hsla_alpha(line_tone, 0.08);
                        let mut row = div()
                            .p(px(5.))
                            .rounded(px(4.))
                            .bg(row_bg)
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .child(
                                div()
                                    .text_color(rgb(line_tone))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(marker),
                            );
                        if let Some(other) = partner {
                            let (pref, mid, suff) = intra_line_diff_parts(line, other);
                            if !pref.is_empty() {
                                row = row.child(pref);
                            }
                            if !mid.is_empty() {
                                let display_mid = if mid.trim().is_empty() {
                                    "·".repeat(mid.chars().count().max(1))
                                } else {
                                    mid
                                };
                                row = row.child(
                                    div()
                                        .px(px(2.))
                                        .rounded(px(3.))
                                        .bg(Palette::hsla_alpha(line_tone, 0.24))
                                        .text_color(rgb(pal.ink))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(display_mid),
                                );
                            }
                            if !suff.is_empty() {
                                row = row.child(suff);
                            }
                        } else {
                            row = row.child(line.to_owned());
                        }
                        preview = preview.child(row);
                    }
                    d = d
                        .child(hint(lang(
                            "预览前 240 行改动，应用后可撤销。",
                            "Preview up to 240 changed lines. Apply as one undoable edit.",
                        )))
                        .child(preview.overflow_y_scrollbar())
                        .footer_action(
                            UiButton::new(
                                "apply-style",
                                lang("应用到全文", "Apply to document"),
                                pal,
                            )
                            .tone(ButtonTone::Primary)
                            .disabled(!editable)
                            .on_click(c.listener(|wb, _, w, c| wb.accept_typeset(w, c))),
                        );
                } else {
                    d = d.child(hint(lang("未发现需要调整的内容。", "No changes needed.")));
                }
            }
            Paste => {
                let enabled = self.prefs.smart_paste;
                d=d.child(hint(lang("Ctrl+V 优先将网页选区和 Excel 表格转换成 Markdown。截图与图片文件仍遵循图片保存设置。","Ctrl+V converts selected web content and Excel tables to Markdown. Screenshots and files follow image settings.")))
                    .child(hint(lang("Ctrl+Shift+V 可随时只粘贴纯文本。","Use Ctrl+Shift+V for plain text.")))
                    .child(UiButton::new("smart-paste",if enabled{lang("已开启 · 点击关闭","On · Turn off")}else{lang("已关闭 · 点击开启","Off · Turn on")},pal)
                        .on_click(c.listener(|wb,_,_,c|{wb.prefs.smart_paste = !wb.prefs.smart_paste;wb.persist_prefs();wb.apply_prefs_to_tabs(c);c.notify();})));
            }
            _ => {
                let stats = state.stats;
                let today_val = state.counts.today_words();
                let daily = if state.counts.today.is_some() {
                    format!("{today_val:+}")
                } else {
                    "—".to_owned()
                };
                let summary = if self.prefs.language.is_english() {
                    format!(
                        "Net today  {daily}     ·     {}     ·     {} min read",
                        word_count(self.prefs.language, stats.words),
                        stats.read_minutes
                    )
                } else {
                    format!(
                        "今日净增  {daily}    ·    全文 {} 字    ·    阅读约 {} 分钟",
                        stats.words, stats.read_minutes
                    )
                };
                d = d
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(summary),
                    )
                    .child(hint(lang(
                        "今日统计所有文稿的字数变化，含粘贴和删除。分节汇总包含子标题字数，点击可跳转。",
                        "Today's net change includes edits across documents. Sections include subsections; click to jump.",
                    )));

                let goal = self.prefs.daily_word_goal;
                let mut goal_row = div().flex().items_center().flex_wrap().gap(px(6.)).child(
                    div()
                        .text_size(px(12.5))
                        .text_color(rgb(pal.muted))
                        .child(lang("每日目标:", "Daily goal:")),
                );
                for (gi, preset) in [0u32, 500, 1000, 2000, 3000].into_iter().enumerate() {
                    let lbl = if preset == 0 {
                        lang("关闭", "Off").to_owned()
                    } else {
                        preset.to_string()
                    };
                    goal_row = goal_row.child(
                        UiButton::new(("goal-preset", gi), lbl, pal)
                            .scale(ButtonScale::Sm)
                            .tone(if goal == preset {
                                ButtonTone::Primary
                            } else {
                                ButtonTone::Secondary
                            })
                            .on_click(c.listener(move |wb, _, _, c| {
                                wb.prefs.daily_word_goal = preset;
                                wb.persist_prefs();
                                c.notify();
                            })),
                    );
                }
                d = d.child(goal_row);

                if goal > 0 {
                    let done = today_val.max(0) as f32;
                    let ratio = (done / goal as f32).clamp(0.0, 1.0);
                    let bar_color = if done >= goal as f32 {
                        pal.success
                    } else {
                        pal.accent
                    };
                    d = d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_size(px(12.))
                                    .text_color(rgb(pal.muted))
                                    .child(format!("{} / {goal}", today_val.max(0)))
                                    .child(format!("{}%", (ratio * 100.0).round() as u32)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(6.))
                                    .rounded(px(999.))
                                    .bg(Palette::hsla_alpha(pal.border, 0.45))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui_kit::relative(ratio))
                                            .rounded(px(999.))
                                            .bg(rgb(bar_color)),
                                    ),
                            ),
                    );
                }

                let recent = state.counts.recent_days(7);
                if !recent.is_empty() {
                    let mut strip = div().flex().flex_wrap().gap(px(6.)).py(px(2.)).child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(pal.muted))
                            .child(lang("近 7 日:", "Last 7d:")),
                    );
                    for (day, count) in recent {
                        let short_day = day.get(5..).unwrap_or(&day).to_owned();
                        strip = strip.child(
                            div()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(rgb(pal.surface))
                                .text_size(px(12.))
                                .text_color(rgb(pal.ink))
                                .child(format!("{short_day}: {count:+}")),
                        );
                    }
                    d = d.child(strip);
                }

                let mut rows = div().id("section-count").max_h(px(220.)).flex().flex_col();
                for (sec_idx, (level, title, _own, subtree, byte_offset)) in
                    state.sections.iter().enumerate().take(500)
                {
                    let offset = *byte_offset;
                    rows = rows.child(
                        div()
                            .id(("stat-sec", sec_idx))
                            .flex()
                            .items_center()
                            .py(px(4.))
                            .px(px(6.))
                            .pl(px(f32::from(*level) * 12.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|h| h.bg(rgb(pal.hover)))
                            .on_click(c.listener(move |wb, _, w, c| {
                                wb.close_tools(w, c);
                                if let Some(t) = wb.tabs.get(wb.active_tab) {
                                    t.writer.update(c, |v, c| {
                                        if let Some((pos, _, _)) =
                                            v.cached_headings().get(sec_idx).cloned()
                                        {
                                            v.jump_to_outline_pos(pos, w, c);
                                        } else {
                                            v.jump_to_source_offset_cx(offset, c);
                                            v.focus(w, c);
                                        }
                                    });
                                }
                            }))
                            .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                            .child(div().text_color(rgb(pal.accent)).child(subtree.to_string())),
                    );
                }
                if state.sections.len() > 500 {
                    rows = rows.child(hint(lang("显示前 500 节", "First 500 sections shown")));
                }
                d = d.child(rows.overflow_y_scrollbar());
            }
        }
        if let Some(error) = state.error {
            d = d.child(UiInlineNotice::new(FeedbackTone::Error, error, pal));
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snippet_triggers_have_limits_and_unicode_support() {
        assert_eq!(trigger("我写;日报"), Some(("日报", ';')));
        assert_eq!(trigger("我写；日报"), Some(("日报", '；')));
        assert_eq!(trigger(";abc_1"), Some(("abc_1", ';')));
        for s in [";bad key", ";", "；", ";a\nb", ";#", "name"] {
            assert_eq!(trigger(s), None);
        }
        assert!(!valid_key(&"字".repeat(33)));
        assert!(!template_content("{{date}} {{time}}").contains('{'));

        let (expanded, cursor) =
            template_content_with_ctx("# {{title}} ({{filename}})\n{{cursor}}end", "Doc", "a.md");
        assert_eq!(expanded, "# Doc (a.md)\nend");
        assert_eq!(cursor, Some("# Doc (a.md)\n".len()));

        let (pref, mid, suff) = intra_line_diff_parts("用 MarkType 写作", "用MarkType写作");
        assert_eq!(pref, "用");
        assert_eq!(mid, " MarkType ");
        assert_eq!(suff, "写作");
    }
}
