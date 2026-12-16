//! Local writing tools. Template creation and snippet insertion always use
//! the editor's undo stack. Formatting is previewed before changing the text.
use super::*;
use crate::desktop::ui::ButtonScale;
use gpui_kit::component::input::{Textarea, TextareaState};
mod counts;
mod text;

#[derive(Default)]
pub(super) struct Writing {
    tool: Option<Tool>,
    pub(super) counts: counts::Counts,
    form: Option<SnippetForm>,
    source: Option<(usize, u64, String)>,
    diff: Vec<(bool, String)>,
    stats: DocumentStats,
    sections: Vec<(u8, String, usize)>,
    error: Option<&'static str>,
}

struct SnippetForm {
    key: Entity<InputState>,
    value: Entity<TextareaState>,
    confirm: bool,
}

impl Writing {
    pub(super) fn input_focused(&self, w: &Window, cx: &App) -> bool {
        self.form.as_ref().is_some_and(|f| {
            f.key.read(cx).focus_handle(cx).is_focused(w)
                || f.value.read(cx).focus_handle(cx).is_focused(w)
        })
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.form
            .as_ref()
            .is_some_and(|f| f.key.read(cx).is_composing() || f.value.read(cx).is_composing())
    }
    pub(super) fn reset(&mut self) {
        self.form = None;
        self.source = None;
        self.error = None;
        self.sections.clear();
        self.diff.clear();
        self.tool = None;
    }
}

fn template_content(text: &str) -> String {
    let now = chrono::Local::now();
    text.replace("{{date}}", &now.format("%Y-%m-%d").to_string())
        .replace("{{time}}", &now.format("%H:%M").to_string())
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.chars().count() <= 32
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

fn trigger(prefix: &str) -> Option<&str> {
    prefix
        .rsplit_once(';')
        .map(|(_, s)| s)
        .filter(|key| valid_key(key))
}

fn insert(
    v: &mut Writer,
    text: &str,
    remove: &str,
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
        let changed = if (value.starts_with("https://") || value.starts_with("http://"))
            && !value.contains(char::is_whitespace)
        {
            v.prose.paste_plain_text(text)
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
        let changed = v.editor.replace(selection, text).unwrap_or_default();
        if changed {
            v.caret_placed = true;
            v.changed(w, c);
        }
        changed
    }
}

impl Workbench {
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
        let key = if v.is_prose_mode() {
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
            trigger(&prefix).map(str::to_owned)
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
            trigger(&v.markdown_source()[..sel.head]).map(str::to_owned)
        };
        let Some(key) = key else { return false };
        let Some(text) = self.prefs.snippets.get(&key) else {
            return false;
        };
        tab.writer.update(c, |v, c| {
            insert(v, &template_content(text), &format!(";{key}"), w, c)
        })
    }

    fn new_from(&mut self, body: &str, w: &mut Window, c: &mut Context<Self>) {
        let prev = self.next_tab_id;
        self.close_tools(w, c);
        self.new_document(w, c);
        if self.next_tab_id != prev {
            self.apply_tool_edit(template_content(body), w, c);
        }
    }

    fn snippet_form(&mut self, key: String, w: &mut Window, c: &mut Context<Self>) {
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
        let text = form.value.read(c).value().to_string();
        if remove {
            if !self.prefs.snippets.contains_key(&key) {
                return;
            }
            if !form.confirm {
                self.writing.form.as_mut().unwrap().confirm = true;
                c.notify();
                return;
            }
            self.prefs.snippets.remove(&key);
            self.snippet_form(String::new(), w, c);
        } else if !valid_key(&key)
            || text.trim().is_empty()
            || text.len() > 65536
            || (self.prefs.snippets.len() >= 100 && !self.prefs.snippets.contains_key(&key))
        {
            self.writing.error=Some(self.tool_text("缩写限 1–32 个字母、汉字、数字、连字符或下划线。正文限 1–65536 字节，最多 100 项。","Use a 1–32 character name with letters, digits, _ or -. Enter up to 64 KiB, 100 snippets maximum."));
            c.notify();
            return;
        } else {
            self.prefs.snippets.insert(key, text);
            self.writing.error = None;
            self.writing.form.as_mut().unwrap().confirm = false;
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

    pub(super) fn open_writing(&mut self, tool: Tool, w: &mut Window, c: &mut Context<Self>) {
        self.writing.reset();
        self.writing.tool = Some(tool);
        self.overlay = OverlayKind::Writing;
        match tool {
            Tool::Snippet => self.snippet_form(String::new(), w, c),
            Tool::Stats => {
                self.observe_counts(true, c);
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let v = tab.writer.read(c);
                    self.writing.stats =
                        crate::mv_core::document::count_document_stats(v.markdown_source());
                    self.writing.sections = text::sections(v.markdown_source());
                }
            }
            Tool::Typeset => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let v = tab.writer.read(c);
                    let s = v.markdown_source();
                    let next = text::typeset(s);
                    if next != s {
                        self.writing.diff = super::revisions::differences(s, &next);
                        self.writing.source = Some((tab.id, v.editor.document.revision(), next));
                    }
                }
            }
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
                let mut list = div().id("templates").max_h(px(350.)).overflow_y_scroll();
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
                            .py(px(6.))
                            .child(
                                UiButton::new(("new-tpl", i), name, pal)
                                    .tone(ButtonTone::Secondary)
                                    .on_click(c.listener(move |wb, _, w, c| wb.new_from(md, w, c))),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(pal.muted))
                                    .child(desc),
                            ),
                    );
                }
                for (i, (key, body)) in self.prefs.snippets.iter().enumerate() {
                    let body = body.clone();
                    list = list.child(
                        div().py(px(4.)).child(
                            UiButton::new(("new-custom", i), key.clone(), pal)
                                .on_click(c.listener(move |wb, _, w, c| wb.new_from(&body, w, c))),
                        ),
                    );
                }
                d = d
                    .child(hint(lang(
                        "新建一份未保存的草稿。自定义模板可在「文本片段」里保存。",
                        "Create an unsaved draft. Use Snippets to save custom templates.",
                    )))
                    .child(list);
            }
            Snippet => {
                let Some(f) = state.form.as_ref() else {
                    return d;
                };
                let mut list = div()
                    .id("snip-list")
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.));
                for (i, key) in self.prefs.snippets.keys().enumerate() {
                    let k = key.clone();
                    list = list.child(
                        UiButton::new(("snippet", i), format!(";{key}"), pal)
                            .scale(ButtonScale::Sm)
                            .on_click(
                                c.listener(move |wb, _, w, c| wb.snippet_form(k.clone(), w, c)),
                            ),
                    );
                }
                let key = f.key.read(c).value().trim().to_owned();
                let existing = self.prefs.snippets.contains_key(&key);
                d=d.child(hint(lang("输入英文分号和缩写后按 Tab 展开。支持 {{date}} 和 {{time}}，也可作为新建模板。","Type ;name then Tab. Supports {{date}} and {{time}}. Saved snippets also appear as templates.")))
                    .child(list).child(UiTextField::new(&f.key)).child(Textarea::new(&f.value))
                    .footer_action(UiButton::new("remove-snip",if f.confirm{lang("确认删除","Confirm removal")}else{lang("删除","Delete")},pal)
                        .tone(ButtonTone::Danger).disabled(!existing).on_click(c.listener(|wb,_,w,c|wb.save_snippet(true,w,c))))
                    .footer_action(UiButton::new("store-snip",if existing{lang("更新片段","Update")}else{lang("保存片段","Save")},pal)
                        .on_click(c.listener(|wb,_,w,c|wb.save_snippet(false,w,c))))
                    .footer_action(UiButton::new("insert-snip",lang("插入正文","Insert"),pal).disabled(!editable)
                        .tone(ButtonTone::Primary).on_click(c.listener(|wb,_,w,c|{
                            let Some(form)=&wb.writing.form else{return;};
                            let text=template_content(&form.value.read(c).value());
                            if text.trim().is_empty(){return;}
                            if wb.tabs.get(wb.active_tab).is_some_and(|tab|tab.writer.update(c,|v,c|insert(v,&text,"",w,c))){
                                wb.close_tools(w,c);
                            }
                        })));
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
                d=d.child(hint(lang("调整汉字与英文、数字间的空格和部分中文标点，跳过代码、公式、链接和表格。","Adjust spacing and punctuation around Chinese text. Skip code, math, links and tables.")));
                if state.source.is_some() {
                    let mut preview = div()
                        .id("typeset-preview")
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .text_size(px(13.));
                    for (add, s) in &state.diff {
                        preview = preview.child(
                            div()
                                .p(px(5.))
                                .bg(Palette::hsla_alpha(
                                    if *add { pal.success } else { pal.danger },
                                    0.1,
                                ))
                                .child(format!("{} {s}", if *add { "+" } else { "−" })),
                        );
                    }
                    d = d
                        .child(hint(lang(
                            "预览前 240 行改动，应用后可撤销。",
                            "Preview up to 240 changed lines. Apply as one undoable edit.",
                        )))
                        .child(preview)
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
                let daily = state
                    .counts
                    .today
                    .map(|v| format!("{v:+}"))
                    .unwrap_or_else(|| "—".to_owned());
                let summary = if self.prefs.language.is_english() {
                    format!(
                        "Net today  {daily}     ·     {} words     ·     {} min read",
                        stats.words, stats.read_minutes
                    )
                } else {
                    format!(
                        "今日净增  {daily}    ·    全文 {} 字    ·    阅读约 {} 分钟",
                        stats.words, stats.read_minutes
                    )
                };
                d=d.child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(summary))
                    .child(hint(lang("今日统计所有文稿的字数变化，含粘贴和删除。分节统计到下一标题为止。","Today's net change includes pastes and deletions across documents. Sections end at the next heading.")));
                let mut rows = div()
                    .id("section-count")
                    .max_h(px(320.))
                    .overflow_y_scroll();
                for (level, title, n) in state.sections.iter().take(500) {
                    rows = rows.child(
                        div()
                            .flex()
                            .items_center()
                            .py(px(4.))
                            .pl(px(f32::from(*level) * 12.))
                            .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                            .child(div().text_color(rgb(pal.accent)).child(n.to_string())),
                    );
                }
                if state.sections.len() > 500 {
                    rows = rows.child(hint(lang("显示前 500 节", "First 500 sections shown")));
                }
                d = d.child(rows);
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
        assert_eq!(trigger("我写;日报"), Some("日报"));
        assert_eq!(trigger(";abc_1"), Some("abc_1"));
        for s in [";bad key", ";", ";a\nb", ";#", "name"] {
            assert_eq!(trigger(s), None);
        }
        assert!(!valid_key(&"字".repeat(33)));
        assert!(!template_content("{{date}} {{time}}").contains('{'));
    }
}
