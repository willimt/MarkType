//! Bounded rows keep the image manager usable even for long documents.

use super::*;
use crate::desktop::ui::UiSwitch;
use gpui_kit::{Bounds, MouseMoveEvent, MouseUpEvent, ObjectFit};

const ROWS: usize = 5;
type RowDetails<'a> = (
    String,
    String,
    Option<PathBuf>,
    Option<&'a Result<String, String>>,
);

fn line() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

fn note(pal: Palette, text: impl Into<String>) -> Div {
    div()
        .text_color(rgb(pal.muted))
        .text_size(px(13.))
        .child(text.into())
}

fn field(pal: Palette, panel: &Panel, label: &'static str, field: Field) -> Div {
    div()
        .flex_1()
        .min_w(px(88.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(note(pal, label))
        .child(UiTextField::new(panel.field(field)).small())
}

fn option_switch(
    id: &'static str,
    title: &'static str,
    checked: bool,
    is_upload: bool,
    update: fn(&mut UploadOptions, bool),
    cx: &Context<Workbench>,
) -> UiSwitch {
    let entity = cx.entity();
    UiSwitch::new(id, checked)
        .label(title)
        .on_toggle(move |value, _, cx| {
            entity.update(cx, |wb, cx| {
                if let Some(p) = &mut wb.image_tools.panel {
                    update(
                        if is_upload {
                            &mut p.upload
                        } else {
                            &mut p.copy
                        },
                        value,
                    );
                    p.preview = None;
                    p.notice = None;
                    cx.notify();
                }
            })
        })
}

fn options(panel: &Panel, upload: bool, en: bool, pal: Palette, cx: &Context<Workbench>) -> Div {
    let options = if upload { panel.upload } else { panel.copy };
    let width = if upload {
        Field::UploadLimit
    } else {
        Field::Limit
    };
    let mut row = line()
        .gap(px(18.))
        .child(option_switch(
            "img-opt-compress",
            tr_image(en, "压缩图片", "Compress"),
            options.compress,
            upload,
            |options, value| options.compress = value,
            cx,
        ))
        .child(option_switch(
            "img-opt-webp",
            tr_image(en, "转为 WebP", "Convert to WebP"),
            options.webp,
            upload,
            |options, value| options.webp = value,
            cx,
        ))
        .child(field(
            pal,
            panel,
            tr_image(
                en,
                "最大宽度（px · 留空不限）",
                "Max width in px · blank for no limit",
            ),
            width,
        ));
    if options.compress {
        let active_q = options.effective_quality();
        let mut qbar = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(note(pal, tr_image(en, "JPEG 质量:", "JPEG quality:")));
        for q in [90u8, 82u8, 70u8] {
            let entity = cx.entity();
            qbar = qbar.child(
                UiButton::new(
                    ("img-q", (usize::from(upload) << 8) + usize::from(q)),
                    format!("{q}%"),
                    pal,
                )
                .scale(ButtonScale::Sm)
                .tone(if active_q == q {
                    ButtonTone::Primary
                } else {
                    ButtonTone::Secondary
                })
                .on_click(move |_, _, cx| {
                    entity.update(cx, |wb, cx| {
                        if let Some(p) = &mut wb.image_tools.panel {
                            let target = if upload { &mut p.upload } else { &mut p.copy };
                            target.quality = q;
                            p.preview = None;
                            p.notice = None;
                            cx.notify();
                        }
                    });
                }),
            );
        }
        row = row.child(qbar);
    }
    row
}

impl Panel {
    fn count(&self) -> usize {
        if self.tab == Tab::Cleanup {
            self.inventory
                .as_ref()
                .map_or(0, |inventory| inventory.items.len())
        } else {
            self.pictures.len()
        }
    }

    fn count_for(&self, action: Action) -> usize {
        if self.tab == Tab::Cleanup {
            return self.selected.len();
        }
        self.selected
            .iter()
            .filter_map(|&i| self.pictures.get(i))
            .filter(|pic| action.applies(pic))
            .count()
    }

    fn row_details(&self, index: usize, en: bool, cache: &RemoteImageCache) -> RowDetails<'_> {
        if self.tab == Tab::Cleanup
            && let Some(inventory) = &self.inventory
        {
            let item = &inventory.items[index];
            return (
                display_path(&item.path),
                format_bytes(item.bytes),
                self.workspace.as_deref().map(|root| root.join(&item.path)),
                None,
            );
        }
        let pic = &self.pictures[index];
        let kind = if pic.remote() {
            "HTTPS"
        } else if pic.local() {
            tr_image(en, "本地", "Local")
        } else {
            tr_image(en, "不支持", "Unsupported")
        };
        let caption = if pic.caption.is_empty() {
            tr_image(en, "无图注", "No caption")
        } else {
            pic.caption.as_str()
        };
        let title = format!("{}   {kind}  ·  {caption}", index + 1);
        let url = refs::display_url(&pic.url);
        (
            title,
            url,
            self.target.preview(&pic.url, cache),
            self.messages.get(index).and_then(Option::as_ref),
        )
    }
}

impl Workbench {
    fn image_tabs(&self, panel: &Panel, pal: Palette, en: bool, cx: &Context<Self>) -> UiSegmented {
        let mut tabs = UiSegmented::new("image-tool-tabs", pal);
        for (tab, zh, english) in [
            (Tab::Manage, "文稿图片", "Images"),
            (Tab::Edit, "编辑副本", "Edit copies"),
            (Tab::Host, "更换图床", "Change host"),
            (Tab::Upload, "上传选项", "Uploads"),
            (Tab::Cleanup, "清理", "Cleanup"),
        ] {
            let entity = cx.entity();
            tabs = tabs.item(tr_image(en, zh, english), panel.tab == tab, move |_, cx| {
                entity.update(cx, |wb, c| {
                    if let Some(p) = &mut wb.image_tools.panel {
                        if (p.tab == Tab::Cleanup) != (tab == Tab::Cleanup) {
                            p.reset_list();
                        }
                        p.tab = tab;
                        p.preview = None;
                        p.notice = None;
                        c.notify();
                    }
                })
            });
        }
        tabs
    }

    fn image_rows(&self, panel: &Panel, pal: Palette, en: bool, cx: &Context<Self>) -> Div {
        let total = panel.count();
        let selected = panel.selected.len();
        let cleaning = panel.tab == Tab::Cleanup;
        if total == 0 {
            return note(
                pal,
                if cleaning {
                    tr_image(en, "没有待清理图片。", "No unused images found.")
                } else {
                    tr_image(
                        en,
                        "当前文稿中没有可管理的图片。",
                        "No image references in this document.",
                    )
                },
            );
        }
        let select = |id: &'static str, title: &'static str, remote: Option<bool>, clear: bool| {
            UiButton::new(id, title, pal)
                .scale(ButtonScale::Sm)
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(move |wb, _, _, c| {
                    if let Some(p) = &mut wb.image_tools.panel {
                        p.reset_list();
                        if !clear {
                            p.selected = (0..p.count())
                                .filter(|&i| match remote {
                                    Some(true) => p.pictures[i].remote(),
                                    Some(false) => p.pictures[i].local(),
                                    None => true,
                                })
                                .collect();
                        }
                        p.notice = None;
                        c.notify();
                    }
                }))
        };
        let count = if en {
            format!("{selected} of {total} selected")
        } else {
            format!("已选 {selected} / {total} 项")
        };
        let mut head = line()
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(pal.accent))
                    .child(count),
            )
            .child(select(
                "image-all",
                tr_image(en, "全选", "All"),
                None,
                false,
            ));
        if !cleaning {
            head = head
                .child(select(
                    "image-local",
                    tr_image(en, "仅本地", "Local"),
                    Some(false),
                    false,
                ))
                .child(select(
                    "image-remote",
                    tr_image(en, "仅外链", "HTTPS"),
                    Some(true),
                    false,
                ));
        }
        head = head.child(select(
            "image-none",
            tr_image(en, "清空选择", "Clear"),
            None,
            true,
        ));
        let pages = total.div_ceil(ROWS);
        let page = panel.page.min(pages - 1);
        if pages > 1 {
            let goto = |id: &'static str, title: &'static str, next: usize| {
                UiButton::new(id, title, pal)
                    .scale(ButtonScale::Sm)
                    .disabled(next == page)
                    .on_click(cx.listener(move |wb, _, _, c| {
                        if let Some(p) = &mut wb.image_tools.panel {
                            p.page = next;
                            c.notify();
                        }
                    }))
            };
            head = head
                .child(div().flex_1())
                .child(goto("image-back", "‹", page.saturating_sub(1)))
                .child(note(pal, format!("{} / {pages}", page + 1)))
                .child(goto("image-forward", "›", (page + 1).min(pages - 1)));
        }
        let mut rows = div().flex().flex_col().gap(px(5.)).child(head);
        for index in page * ROWS..((page + 1) * ROWS).min(total) {
            let (title, url, thumb, status) = panel.row_details(index, en, &self.image_cache);
            let selected = panel.selected.contains(&index);
            let mark = div()
                .size(px(17.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if selected { pal.accent } else { pal.border }))
                .when(selected, |d| {
                    d.bg(rgb(pal.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(pal.paper))
                        .text_size(px(13.))
                        .child("✓")
                });
            let mut description = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.5))
                        .text_color(rgb(pal.ink))
                        .child(title),
                )
                .child(note(pal, url).truncate());
            if let Some(value) = status {
                let (color, text) = match value {
                    Ok(ok) => (pal.success, ok),
                    Err(error) => (pal.danger, error),
                };
                description = description.child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(rgb(color))
                        .child(text.clone()),
                );
            }
            let thumbnail = div()
                .w(px(62.))
                .h(px(40.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .bg(rgb(pal.surface))
                .overflow_hidden()
                .when_some(thumb, |div, path| {
                    div.child(
                        gpui_kit::img(path)
                            .size(px(40.))
                            .object_fit(ObjectFit::Contain),
                    )
                });
            rows = rows.child(
                div()
                    .id(("image-reference", index))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .cursor_pointer()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .border_1()
                    .bg(rgb(if selected { pal.accent_soft } else { pal.paper }))
                    .border_color(rgb(if selected { pal.accent } else { pal.border }))
                    .hover(move |d| d.bg(rgb(pal.hover)))
                    .child(mark)
                    .child(thumbnail)
                    .child(description)
                    .on_click(cx.listener(move |wb, _, _, c| {
                        if let Some(p) = &mut wb.image_tools.panel {
                            if !p.selected.remove(&index) {
                                p.selected.insert(index);
                            }
                            p.preview = None;
                            p.notice = None;
                            c.notify();
                        }
                    })),
            );
        }
        rows
    }

    fn image_confirm(&self, panel: &Panel, task: Action, en: bool, pal: Palette, cx: &App) -> Div {
        let count = panel.count_for(task);
        let bucket = &self.prefs.s3.bucket;
        let description = match task {
            Action::Upload if en => format!("Upload {} to “{bucket}” and update the document? Original files stay in place.", en_count(count, "local image", "local images")),
            Action::Upload => format!("将 {count} 处本地图片上传到「{bucket}」并替换链接？原文件会保留。"),
            Action::Download if en => format!("Download {} and use local links in the document?", en_count(count, "HTTPS image", "HTTPS images")),
            Action::Download => format!("访问原服务器，下载 {count} 处 HTTPS 图片并替换为本地链接？"),
            Action::Migrate if en => format!("Download {} and upload to “{bucket}”? Existing files will remain on the old host.", en_count(count, "remote image", "remote images")),
            Action::Migrate => format!("下载所选 {count} 处外链图片并上传到「{bucket}」？旧图床上的文件会保留。"),
            Action::Check => tr_image(en, "检查所选文件和链接？检查 HTTPS 图片时会向原服务器发起请求，不使用本地缓存。", "Check selected files and links? HTTPS images are requested directly from their servers.").to_owned(),
            Action::Replace => tr_image(en, "只改写匹配的图片地址，不会迁移文件。请确认图片已复制到新地址。", "Only matching URLs will change. Confirm the files already exist at the new addresses.").to_owned(),
            Action::Copy if en => format!("Save edited copies and update {}? Originals stay unchanged.", en_count(count, "image link", "image links")),
            Action::Copy => format!("为所选 {count} 处图片保存编辑副本并替换链接？不会改动原图。"),
            Action::Archive if en => format!("Rescan the workspace and move up to {} into .marktype-image-archive? Other applications and closed external documents cannot be checked.", en_count(count, "unreferenced file", "unreferenced files")),
            Action::Archive => format!("重新检查工作区后，将最多 {count} 张未引用图片移到 .marktype-image-archive？无法检查其他应用或工作区外未打开的文稿。"),
            Action::Restore => tr_image(en, "将上次归档的图片放回原位？遇到同名文件会跳过。", "Restore the last archive to its original folders? Existing files are skipped.").to_owned(),
            _ => String::new(),
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(UiInlineNotice::new(FeedbackTone::Warning, description, pal));
        if task == Action::Replace
            && let Ok((from, to)) = panel.prefixes(en, cx)
        {
            body = body.child(note(pal, format!("{from}  →  {to}")));
        }
        if matches!(task, Action::Check | Action::Download | Action::Migrate)
            && panel.count_for(Action::Download) > 0
        {
            body = body.child(note(pal, tr_image(en,
                "仅访问公开 HTTPS 地址。每批最多请求 128 次，90 秒后停止发起新请求。",
                "Public HTTPS only. Up to 128 requests per batch. New requests stop after 90 seconds.")));
        }
        if matches!(task, Action::Upload | Action::Migrate) {
            let options = UploadOptions::saved(&self.prefs);
            let mut labels = Vec::new();
            if options.compress {
                labels.push(tr_image(en, "压缩", "Compress").to_owned());
            }
            if options.webp {
                labels.push("WebP".to_owned());
            }
            if options.max_width > 0 {
                labels.push(format!(
                    "{} ≤ {} px",
                    tr_image(en, "宽度", "Width"),
                    options.max_width
                ));
            }
            if labels.is_empty() {
                labels.push(tr_image(en, "原图上传", "Upload originals").to_owned());
            }
            body = body.child(note(pal, labels.join(" · ")));
        }
        if task.mutates() {
            body = body.child(note(pal, tr_image(en,"成功项会一次更新到当前文稿。撤销会恢复链接，已写入的文件仍会保留。","Successful links are applied in one edit. Undo restores links and keeps the saved files.")));
        }
        let selected = panel
            .selected
            .iter()
            .copied()
            .filter(|&i| panel.tab == Tab::Cleanup || task.applies(&panel.pictures[i]));
        for i in selected.take(5) {
            let (title, url, _, _) = panel.row_details(i, en, &self.image_cache);
            body = body.child(note(pal, format!("{title}   {url}")).truncate());
        }
        if count > 5 {
            body = body.child(note(pal, format!("+ {}", count - 5)));
        }
        body
    }

    pub(in crate::desktop::workbench) fn render_image_tools(
        &mut self,
        pal: Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let en = self.prefs.language.is_english();
        let lang = |zh, english| tr_image(en, zh, english);
        let entity = cx.entity();
        let mut dialog =
            UiDialog::new("image-tools-dialog", lang("图片管理", "Manage images"), pal)
                .width(860.)
                .on_dismiss(move |w, c| entity.update(c, |wb, c| wb.dismiss_image_tools(w, c)));
        let close = |title: &'static str| {
            UiButton::new("img-tool-close", title, pal)
                .tone(ButtonTone::Ghost)
                .on_click(cx.listener(|wb, _, w, c| wb.dismiss_image_tools(w, c)))
        };
        let Some(panel) = &self.image_tools.panel else {
            return dialog
                .footer_action(close(lang("关闭", "Close")))
                .into_any_element();
        };
        if let Some(work) = &self.image_tools.running {
            let mut title = work.task.label(en).to_owned();
            if work.total > 0 {
                title.push_str(&format!("   {} / {}", work.done, work.total));
            }
            let stopped = work.stop.load(Ordering::Acquire);
            return dialog.child(note(pal, title))
                .child(note(pal, lang("停止后将保留已写入的文件。已发出的网络请求可能仍会完成。","Stopping keeps files already written. Requests in progress may still finish.")))
                .footer_action(close(if stopped {lang("正在停止…","Stopping…")} else {lang("停止","Stop")}).disabled(stopped))
                .into_any_element();
        }
        if let Some((tone, text)) = &panel.notice {
            dialog = dialog.child(UiInlineNotice::new(*tone, text.clone(), pal));
        }
        if let Some(batch) = &panel.pending {
            let text = batch
                .changes
                .iter()
                .map(|(_, url)| url.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            return dialog
                .footer_action(
                    UiButton::new("image-forget", lang("放弃结果", "Discard results"), pal)
                        .tone(ButtonTone::Danger)
                        .on_click(cx.listener(|wb, _, _, c| {
                            if let Some(p) = &mut wb.image_tools.panel {
                                p.pending = None;
                                p.notice = None;
                            }
                            c.notify();
                        })),
                )
                .footer_action(
                    UiButton::new(
                        "image-copy-results",
                        lang("复制地址", "Copy addresses"),
                        pal,
                    )
                    .on_click(cx.listener(move |_, _, _, c| {
                        c.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                    })),
                )
                .footer_action(
                    UiButton::new(
                        "image-use-results",
                        lang("应用到原文稿", "Apply to original"),
                        pal,
                    )
                    .disabled(batch.prepared.is_none() || !panel.target.matches(self, cx, true))
                    .tone(ButtonTone::Primary)
                    .on_click(cx.listener(|wb, _, w, c| {
                        if let Some(batch) =
                            wb.image_tools.panel.as_mut().and_then(|p| p.pending.take())
                        {
                            wb.finish_image_batch(batch, false, w, c);
                        }
                    })),
                )
                .into_any_element();
        }
        if let Some(task) = panel.confirm {
            return dialog
                .child(self.image_confirm(panel, task, en, pal, cx))
                .footer_action(close(lang("返回", "Back")))
                .footer_action(
                    UiButton::new("image-confirm-action", task.label(en), pal)
                        .tone(if task == Action::Archive {
                            ButtonTone::Danger
                        } else {
                            ButtonTone::Primary
                        })
                        .on_click(cx.listener(move |wb, _, w, c| wb.image_action(task, w, c))),
                )
                .into_any_element();
        }

        dialog = dialog.child(self.image_tabs(panel, pal, en, cx));
        let action = |task: Action, primary: bool| {
            let disabled = (!matches!(task, Action::Scan | Action::Restore)
                && panel.count_for(task) == 0)
                || (task.mutates() && !panel.target.matches(self, cx, true));
            UiButton::new(("image-tool-action", task as usize), task.label(en), pal)
                .tone(if primary {
                    ButtonTone::Primary
                } else {
                    ButtonTone::Secondary
                })
                .disabled(disabled)
                .on_click(cx.listener(move |wb, _, w, c| wb.image_action(task, w, c)))
        };
        if !panel.target.matches(self, cx, true) && !matches!(panel.tab, Tab::Upload | Tab::Cleanup)
        {
            dialog = dialog.child(note(
                pal,
                lang(
                    "请在写作模式或源码模式下重新打开图片管理，再修改图片。",
                    "Reopen in writing or source mode to modify pictures.",
                ),
            ));
        }
        dialog = dialog.footer_action(close(lang("关闭", "Close")));
        match panel.tab {
            Tab::Manage => {
                dialog = dialog.child(self.image_rows(panel,pal,en,cx))
                    .child(note(pal,lang("选择图片后批量操作。相同地址只处理一次，图注和排版各自保留。","Select images to process. Repeated URLs are processed once, keeping individual captions and layout.")))
                    .footer_action(action(Action::Check,false))
                    .footer_action(action(Action::Download,false))
                    .footer_action(action(Action::Upload,true));
            }
            Tab::Host => {
                dialog = dialog.child(self.image_rows(panel,pal,en,cx))
                    .child(line()
                        .child(field(pal,panel,lang("旧地址前缀","Old HTTPS prefix"),Field::From))
                        .child(field(pal,panel,lang("新地址前缀","New HTTPS prefix"),Field::To)))
                    .child(note(pal,lang("文件已经搬迁时，替换匹配的 HTTPS 前缀。含查询参数的链接会跳过。需要复制文件时，选择迁移到当前图床。","Replace a matching HTTPS prefix after moving files. URLs with query strings are skipped. Choose migration to copy images to configured storage.")))
                    .footer_action(action(Action::Replace,false))
                    .footer_action(action(Action::Migrate,true));
            }
            Tab::Edit => {
                let rotation = |id: &'static str, text: &'static str, steps: u8| {
                    UiButton::new(id, text, pal)
                        .scale(ButtonScale::Sm)
                        .on_click(cx.listener(move |wb, _, _, c| {
                            if let Some(p) = &mut wb.image_tools.panel {
                                p.turns = (p.turns + steps) % 4;
                                p.preview = None;
                                p.notice = None;
                                c.notify();
                            }
                        }))
                };
                let selection = if let Some((image, detail)) = &panel.preview {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            gpui_kit::img(image.clone())
                                .w_full()
                                .h(px(215.))
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            line().child(note(pal, detail.clone())).child(
                                UiButton::new(
                                    "image-tool-back-to-list",
                                    lang("返回列表", "Back to list"),
                                    pal,
                                )
                                .scale(ButtonScale::Sm)
                                .on_click(cx.listener(
                                    |wb, _, _, c| {
                                        if let Some(p) = &mut wb.image_tools.panel {
                                            p.preview = None;
                                            p.notice = None;
                                            c.notify();
                                        }
                                    },
                                )),
                            ),
                        )
                } else {
                    self.image_rows(panel, pal, en, cx)
                };
                let crop_canvas = if panel.preview.is_none()
                    && panel.selected.len() == 1
                    && let Some(&sel_idx) = panel.selected.iter().next()
                    && let Some(pic) = panel.pictures.get(sel_idx)
                    && let Some(preview_path) = panel.target.preview(&pic.url, &self.image_cache)
                    && let Ok((nw, nh)) = image::image_dimensions(&preview_path)
                    && nw > 0
                    && nh > 0
                {
                    let scale = (440.0 / nw as f32).min(165.0 / nh as f32).min(4.0);
                    let disp_w = (nw as f32 * scale).max(24.0);
                    let disp_h = (nh as f32 * scale).max(24.0);
                    let cur_x = panel
                        .value(Field::X, cx)
                        .parse::<u32>()
                        .unwrap_or(0)
                        .min(nw);
                    let cur_y = panel
                        .value(Field::Y, cx)
                        .parse::<u32>()
                        .unwrap_or(0)
                        .min(nh);
                    let cur_w = panel
                        .value(Field::Width, cx)
                        .parse::<u32>()
                        .unwrap_or(nw.saturating_sub(cur_x))
                        .min(nw.saturating_sub(cur_x));
                    let cur_h = panel
                        .value(Field::Height, cx)
                        .parse::<u32>()
                        .unwrap_or(nh.saturating_sub(cur_y))
                        .min(nh.saturating_sub(cur_y));
                    let has_crop = cur_x > 0 || cur_y > 0 || cur_w < nw || cur_h < nh;
                    let bounds_cell = panel.crop_bounds.clone();
                    let rel_from_pos = |bounds: Bounds<Pixels>, pos: Point<Pixels>| -> (f32, f32) {
                        let w = f32::from(bounds.size.width).max(1.0);
                        let h = f32::from(bounds.size.height).max(1.0);
                        (
                            (f32::from(pos.x - bounds.left()) / w).clamp(0.0, 1.0),
                            (f32::from(pos.y - bounds.top()) / h).clamp(0.0, 1.0),
                        )
                    };
                    let mut frame = div()
                        .id("img-crop-canvas")
                        .relative()
                        .w(px(disp_w))
                        .h(px(disp_h))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(pal.border))
                        .cursor_crosshair()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |wb, ev: &MouseDownEvent, w, cx| {
                                cx.stop_propagation();
                                if let Some(p) = &mut wb.image_tools.panel
                                    && let Some(bounds) = p.crop_bounds.get()
                                {
                                    let pt = rel_from_pos(bounds, ev.position);
                                    p.crop_drag = Some((pt, pt));
                                    let _ = w;
                                    cx.notify();
                                }
                            }),
                        )
                        .on_mouse_move(cx.listener(move |wb, ev: &MouseMoveEvent, w, cx| {
                            let drag_coords = wb.image_tools.panel.as_mut().and_then(|p| {
                                if ev.pressed_button != Some(MouseButton::Left) {
                                    p.crop_drag = None;
                                    return None;
                                }
                                let (start, _) = p.crop_drag?;
                                let bounds = p.crop_bounds.get()?;
                                let cur = rel_from_pos(bounds, ev.position);
                                p.crop_drag = Some((start, cur));
                                Some((start, cur))
                            });
                            if let Some((start, cur)) = drag_coords {
                                let x0 = (start.0.min(cur.0) * nw as f32).round() as u32;
                                let y0 = (start.1.min(cur.1) * nh as f32).round() as u32;
                                let x1 = (start.0.max(cur.0) * nw as f32).round() as u32;
                                let y1 = (start.1.max(cur.1) * nh as f32).round() as u32;
                                let cw = x1.saturating_sub(x0).max(1).min(nw.saturating_sub(x0));
                                let ch = y1.saturating_sub(y0).max(1).min(nh.saturating_sub(y0));
                                wb.apply_crop_pixels(Some(x0), Some(y0), Some(cw), Some(ch), w, cx);
                            }
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|wb, _: &MouseUpEvent, _, cx| {
                                if let Some(p) = &mut wb.image_tools.panel
                                    && p.crop_drag.take().is_some()
                                {
                                    cx.notify();
                                }
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|wb, _: &MouseUpEvent, _, cx| {
                                if let Some(p) = &mut wb.image_tools.panel
                                    && p.crop_drag.take().is_some()
                                {
                                    cx.notify();
                                }
                            }),
                        )
                        .child(
                            div()
                                .w(px(disp_w))
                                .h(px(disp_h))
                                .on_children_prepainted(move |children, _, _| {
                                    if let Some(first) = children.first() {
                                        bounds_cell.set(Some(*first));
                                    }
                                })
                                .child(
                                    gpui_kit::img(preview_path)
                                        .w(px(disp_w))
                                        .h(px(disp_h))
                                        .object_fit(ObjectFit::Fill),
                                ),
                        );
                    if has_crop {
                        let rx = (cur_x as f32 / nw as f32) * disp_w;
                        let ry = (cur_y as f32 / nh as f32) * disp_h;
                        let rw = (cur_w as f32 / nw as f32) * disp_w;
                        let rh = (cur_h as f32 / nh as f32) * disp_h;
                        frame = frame.child(
                            div()
                                .absolute()
                                .left(px(rx))
                                .top(px(ry))
                                .w(px(rw.max(2.)))
                                .h(px(rh.max(2.)))
                                .border_2()
                                .border_color(rgb(pal.accent))
                                .bg(Palette::hsla_alpha(pal.accent, 0.16)),
                        );
                    }
                    let mut presets = div().flex().flex_col().gap(px(5.));
                    presets = presets.child(note(pal, format!("{nw} × {nh} px"))).child(
                        UiButton::new("crop-reset", tr_image(en, "重置裁切", "Reset"), pal)
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Ghost)
                            .on_click(cx.listener(|wb, _, w, c| {
                                wb.apply_crop_pixels(None, None, None, None, w, c);
                            })),
                    );
                    for (id, label, ar_w, ar_h) in [
                        ("crop-16-9", "16:9", 16.0_f32, 9.0_f32),
                        ("crop-4-3", "4:3", 4.0_f32, 3.0_f32),
                        ("crop-1-1", "1:1", 1.0_f32, 1.0_f32),
                    ] {
                        presets = presets.child(
                            UiButton::new(id, label, pal)
                                .scale(ButtonScale::Sm)
                                .tone(ButtonTone::Secondary)
                                .on_click(cx.listener(move |wb, _, w, c| {
                                    let target_ar = ar_w / ar_h;
                                    let (cw, ch) = if (nw as f32 / nh as f32) > target_ar {
                                        let h = nh;
                                        let w_val =
                                            ((h as f32 * target_ar).round() as u32).clamp(1, nw);
                                        (w_val, h)
                                    } else {
                                        let w_val = nw;
                                        let h = ((w_val as f32 / target_ar).round() as u32)
                                            .clamp(1, nh);
                                        (w_val, h)
                                    };
                                    let x = nw.saturating_sub(cw) / 2;
                                    let y = nh.saturating_sub(ch) / 2;
                                    wb.apply_crop_pixels(
                                        Some(x),
                                        Some(y),
                                        Some(cw),
                                        Some(ch),
                                        w,
                                        c,
                                    );
                                })),
                        );
                    }
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .p(px(8.))
                            .rounded(px(8.))
                            .bg(rgb(pal.surface))
                            .child(frame)
                            .child(presets),
                    )
                } else {
                    None
                };
                dialog = dialog.child(selection)
                    .when_some(crop_canvas, |d, canvas| d.child(canvas))
                    .child(note(pal,lang("从左上角按像素裁剪，再旋转和缩放。宽高留空延伸至原图边缘。预览第一张所选图片。","Crop in pixels from top left, then rotate and resize. Blank dimensions extend to the edges. Preview uses the first selection.")))
                    .child(line()
                        .child(field(pal,panel,lang("左起 X","Left X"),Field::X))
                        .child(field(pal,panel,lang("上起 Y","Top Y"),Field::Y))
                        .child(field(pal,panel,lang("裁剪宽度","Crop width"),Field::Width))
                        .child(field(pal,panel,lang("裁剪高度","Crop height"),Field::Height))
                        .child(rotation("image-left",lang("左转 90°","↶ 90°"),3))
                        .child(note(pal,format!("{}°",u16::from(panel.turns)*90)))
                        .child(rotation("image-right",lang("右转 90°","↷ 90°"),1)))
                    .child(options(panel,false,en,pal,cx))
                    .footer_action(action(Action::Preview,false))
                    .footer_action(action(Action::Copy,true));
            }
            Tab::Upload => {
                dialog = dialog
                    .child(note(pal,lang("适用于上传文稿图片、拖图、粘贴截图和图床迁移。本地原图保持不变。","Applies to document uploads, dropped images, pasted screenshots and migrations. Originals stay unchanged.")))
                    .child(options(panel,true,en,pal,cx))
                    .child(note(pal,lang("JPEG 使用质量 82，PNG 加强无损压缩，WebP 无损编码。只缩小，不放大。GIF、动图和 SVG 原样上传。处理后的单张上限为 20 MiB。","JPEG uses quality 82. PNG and WebP use lossless compression. Small images stay at their original size. GIF, animated images and SVG pass through unchanged. Upload limit is 20 MiB after processing.")))
                    .child(note(pal,lang("存储服务和密钥在「设置 → 图片 → 配置云存储」中管理。","Configure storage and credentials under Settings → Media → Cloud storage.")))
                    .footer_action(UiButton::new("save-upload-options",lang("保存上传选项","Save upload options"),pal)
                        .tone(ButtonTone::Primary).on_click(cx.listener(|wb,_,_,c| wb.save_image_upload_options(c))));
            }
            Tab::Cleanup => {
                dialog = dialog.child(note(pal,lang("仅列出工作区图片目录内由 MarkType 生成、未在工作区文稿或当前窗口任何标签页中找到引用的文件。确认时会重新扫描。","Only unreferenced MarkType files in workspace asset folders are listed. The workspace and all open tabs are checked again before archiving.")));
                if let Some(root) = &panel.workspace {
                    dialog = dialog.child(note(pal, display_path(root)).truncate());
                }
                if let Some(inv) = &panel.inventory {
                    if inv.skipped_links > 0 {
                        let msg = if en {
                            format!(
                                "Safely skipped {} symlink/junction entries during scan.",
                                inv.skipped_links
                            )
                        } else {
                            format!("扫描时已安全跳过 {} 个符号链接条目。", inv.skipped_links)
                        };
                        dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Info, msg, pal));
                    }
                    dialog = dialog.child(self.image_rows(panel, pal, en, cx));
                }
                if let Some(archive) = &self.image_tools.archive {
                    dialog = dialog
                        .child(note(pal, display_path(&archive.dir)))
                        .footer_action(action(Action::Restore, false));
                }
                dialog = dialog
                    .footer_action(action(Action::Scan, false))
                    .footer_action(action(Action::Archive, true));
            }
        }
        dialog.into_any_element()
    }
}
