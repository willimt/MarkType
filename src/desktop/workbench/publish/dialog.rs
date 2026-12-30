use super::*;
use crate::desktop::ui::{ButtonScale, UiSwitch};

const PAGE: usize = 10;

#[derive(Clone, Copy)]
struct Labels(bool);
impl Labels {
    fn t(self, zh: &'static str, en: &'static str) -> &'static str {
        if self.0 { en } else { zh }
    }
}

fn hint(pal: Palette, content: impl IntoElement) -> Div {
    div()
        .min_w_0()
        .text_size(px(13.0))
        .text_color(Palette::hsla(pal.muted))
        .child(content)
}

fn stack() -> Div {
    div().flex().flex_col().gap(px(8.0)).min_w_0()
}
fn toolbar() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.0))
}
fn row(pal: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .min_w_0()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .bg(Palette::hsla(pal.surface))
        .text_color(Palette::hsla(pal.ink))
        .text_size(px(13.5))
}

impl Workbench {
    pub(in crate::desktop::workbench) fn render_publish(
        &mut self,
        pal: Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let l = Labels(self.prefs.language.is_english());
        let state = &self.publish;
        let busy = state.job.is_some();
        let title = match state.mode {
            Mode::Merge => l.t("合并导出 PDF", "Merge documents to PDF"),
            Mode::Preflight => l.t("发布前检查", "Preflight check"),
            Mode::Bundle => l.t("导出文稿资源包", "Export Markdown package"),
        };
        let entity = cx.entity();
        let mut dialog = UiDialog::new("publish-dialog", title, pal)
            .width(if state.mode == Mode::Bundle {
                540.0
            } else {
                660.0
            })
            .on_dismiss(move |window, cx| {
                entity.update(cx, |wb, cx| wb.dismiss_publish(window, cx))
            });
        if state.mode != Mode::Merge
            && let Some(item) = state.entries.first()
        {
            dialog = dialog.child(
                hint(
                    pal,
                    item.path
                        .as_deref()
                        .map(display_path)
                        .unwrap_or_else(|| item.title.clone()),
                )
                .truncate(),
            );
        }
        if let Some(error) = state.error.clone() {
            dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Error, error, pal));
        }
        if let Some(note) = state.note.clone() {
            dialog = dialog.child(UiInlineNotice::new(FeedbackTone::Info, note, pal));
        }
        if busy {
            let msg = match state.mode {
                Mode::Merge => l.t("正在整理文稿和图片…", "Preparing documents and images…"),
                Mode::Preflight => l.t(
                    "正在检查标题、公式、图片和链接…",
                    "Checking headings, formulas, images and links…",
                ),
                Mode::Bundle => l.t("正在准备文稿资源包…", "Preparing your Markdown package…"),
            };
            return dialog
                .child(UiInlineNotice::new(FeedbackTone::Info, msg, pal))
                .footer_action(
                    UiButton::new("publish-stop", l.t("取消", "Cancel"), pal).on_click(
                        cx.listener(|wb, _, _, cx| {
                            wb.publish.job = None;
                            wb.publish.note = Some(
                                if wb.prefs.language.is_english() {
                                    "Cancelled."
                                } else {
                                    "已取消。"
                                }
                                .into(),
                            );
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element();
        }
        let cancel = UiButton::new("publish-close", l.t("关闭", "Close"), pal)
            .tone(ButtonTone::Ghost)
            .on_click(cx.listener(|wb, _, w, cx| wb.dismiss_publish(w, cx)));
        dialog = match state.mode {
            Mode::Merge if state.pending.is_some() => {
                let pending = state.pending.as_ref().unwrap();
                let review = if pending.warnings.is_empty() {
                    stack().child(UiInlineNotice::new(
                        FeedbackTone::Success,
                        l.t(
                            "文稿已合并，可继续设置 PDF。",
                            "Documents merged. Continue to PDF settings.",
                        ),
                        pal,
                    ))
                } else {
                    self.warning_list(&pending.warnings, l, pal, true)
                };
                dialog
                    .child(review)
                    .footer_action(
                        UiButton::new("merge-back", l.t("返回文稿清单", "Back to list"), pal)
                            .on_click(cx.listener(|wb, _, _, cx| {
                                let pending = wb.publish.pending.take();
                                cx.background_executor()
                                    .spawn(async move { drop(pending) })
                                    .detach();
                                cx.notify();
                            })),
                    )
                    .footer_action(
                        UiButton::new(
                            "merge-continue",
                            l.t("继续设置 PDF", "Continue to PDF settings"),
                            pal,
                        )
                        .tone(ButtonTone::Primary)
                        .on_click(cx.listener(|wb, _, _, cx| {
                            if let Some(doc) = wb.publish.pending.take() {
                                wb.prepare_export(ExportFormat::TypstPdf, Some(doc), cx);
                            }
                        })),
                    )
            }
            Mode::Merge => dialog
                .child(self.merge_list(l, pal, cx))
                .child(self.download_option(l, pal, cx))
                .footer_action(cancel)
                .footer_action(
                    UiButton::new("merge-prepare", l.t("设置 PDF…", "PDF settings…"), pal)
                        .tone(ButtonTone::Primary)
                        .disabled(state.entries.len() < 2)
                        .on_click(cx.listener(|wb, _, w, cx| wb.start_merge(w, cx))),
                ),
            Mode::Preflight => dialog
                .child(self.check_results(l, pal, cx))
                .footer_action(cancel)
                .footer_action(
                    UiButton::new(
                        "preflight-local",
                        l.t("重新检查本地内容", "Check locally"),
                        pal,
                    )
                    .on_click(cx.listener(|wb, _, w, cx| wb.run_checks(false, w, cx))),
                )
                .footer_action(
                    UiButton::new(
                        "preflight-network",
                        l.t("联网检查外链", "Check external links"),
                        pal,
                    )
                    .disabled(state.checked.as_ref().is_some_and(|r| r.report.remote == 0))
                    .tone(ButtonTone::Primary)
                    .on_click(cx.listener(|wb, _, w, cx| wb.run_checks(true, w, cx))),
                ),
            Mode::Bundle => {
                if let Some((path, report)) = &state.bundle {
                    let n = report.images;
                    let summary = if l.0 {
                        format!(
                            "ZIP saved · Markdown and {}",
                            en_count(n, "image", "images")
                        )
                    } else {
                        format!("ZIP 已保存 · 文稿和 {n} 张图片")
                    };
                    let path = path.clone();
                    dialog = dialog
                        .child(UiInlineNotice::new(FeedbackTone::Success, summary, pal))
                        .child(hint(pal, display_path(&path)).truncate())
                        .footer_action(
                            UiButton::new(
                                "bundle-reveal",
                                l.t("显示所在文件夹", "Show in folder"),
                                pal,
                            )
                            .on_click(move |_, _, cx| cx.reveal_path(&system_open_path(&path))),
                        );
                    if !report.warnings.is_empty() {
                        dialog = dialog.child(self.warning_list(&report.warnings, l, pal, false));
                    }
                } else {
                    let md_name = tools::bundle_markdown_name(
                        self.publish
                            .entries
                            .first()
                            .and_then(|entry| entry.path.as_deref()),
                    );
                    dialog = dialog
                        .child(
                            stack()
                                .child(
                                    row(pal)
                                        .child(ui_icon(IconName::FileText, 18.0, pal.accent))
                                        .child(md_name.clone()),
                                )
                                .child(
                                    row(pal)
                                        .child(ui_icon(IconName::FolderOpen, 18.0, pal.accent))
                                        .child("assets/"),
                                ),
                        )
                        .child(hint(
                            pal,
                            if l.0 {
                                format!(
                                    "Packages your current edits and images inside the document folder, with duplicates removed. Unzip and open {md_name}. The original stays unchanged."
                                )
                            } else {
                                format!(
                                    "打包当前编辑内容和文稿目录内的图片，相同图片只保存一份。解压后打开 {md_name} 即可阅读，原稿保持不变。"
                                )
                            },
                        ));
                }
                dialog
                    .child(self.download_option(l, pal, cx))
                    .footer_action(cancel)
                    .footer_action(
                        UiButton::new("bundle-save", l.t("保存 ZIP…", "Save ZIP…"), pal)
                            .tone(ButtonTone::Primary)
                            .on_click(cx.listener(|wb, _, w, cx| wb.save_bundle(w, cx))),
                    )
            }
        };
        dialog.into_any_element()
    }

    fn download_option(&self, l: Labels, pal: Palette, cx: &mut Context<Self>) -> Div {
        let entity = cx.entity();
        let mut panel = stack().child(
            UiSwitch::new("publish-download", self.publish.download)
                .label(l.t("下载公开 HTTPS 图片", "Download public HTTPS images"))
                .on_toggle(move |checked, _, cx| {
                    entity.update(cx, |wb, cx| {
                        wb.publish.download = checked;
                        cx.notify();
                    })
                }),
        );
        let desc = if self.publish.download {
            l.t(
                "导出时会访问图片网址。仅下载公开地址的图片，每张最多 20 MiB。",
                "Export will contact image hosts. Public addresses only, up to 20 MiB per image.",
            )
        } else if self.publish.mode == Mode::Bundle {
            l.t(
                "不联网，远程图片保留原链接。",
                "Offline. Remote images retain their original links.",
            )
        } else {
            l.t(
                "不联网，远程图片无法嵌入 PDF。",
                "Offline. Remote images cannot be embedded in the PDF.",
            )
        };
        panel = panel.child(hint(pal, desc));
        panel
    }

    fn warning_list(&self, warnings: &[String], l: Labels, pal: Palette, merge: bool) -> Div {
        let n = warnings.len();
        let title = match (merge, l.0) {
            (true, true) => format!(
                "{} may be missing from the PDF.",
                en_count(n, "image", "images")
            ),
            (true, false) => format!("有 {n} 张图片可能未嵌入 PDF，请核对后继续。"),
            (false, true) if n == 1 => {
                "1 image kept its original link. It may be unavailable offline.".into()
            }
            (false, true) => {
                format!("{n} images kept their original links. They may be unavailable offline.")
            }
            (false, false) => format!("{n} 张图片保留了原链接，离线阅读时可能无法显示。"),
        };
        let mut list = stack().child(UiInlineNotice::new(FeedbackTone::Warning, title, pal));
        for message in warnings.iter().take(12) {
            list = list.child(hint(pal, message.clone()).truncate());
        }
        if n > 12 {
            list = list.child(hint(
                pal,
                l.t("仅列出前 12 项。", "Showing the first 12 items."),
            ));
        }
        list
    }

    fn merge_list(&self, l: Labels, pal: Palette, cx: &mut Context<Self>) -> Div {
        let state = &self.publish;
        let count = state.entries.len();
        let actions = toolbar()
            .child(
                UiButton::new("merge-files", l.t("添加文件", "Add files"), pal)
                    .icon(IconName::FilePlus)
                    .on_click(cx.listener(|wb, _, w, cx| wb.pick_chapters(false, w, cx))),
            )
            .child(
                UiButton::new("merge-folder", l.t("添加文件夹", "Add folder"), pal)
                    .icon(IconName::FolderOpen)
                    .on_click(cx.listener(|wb, _, w, cx| wb.pick_chapters(true, w, cx))),
            )
            .child(
                UiButton::new("merge-tabs", l.t("添加已打开文稿", "Add open tabs"), pal)
                    .on_click(cx.listener(|wb, _, _, cx| wb.add_tabs(cx))),
            )
            .child(
                UiButton::new("merge-clear", l.t("清空", "Clear"), pal)
                    .tone(ButtonTone::Ghost)
                    .disabled(count == 0)
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.publish.entries.clear();
                        wb.publish.note = None;
                        wb.publish.error = None;
                        wb.publish.page = 0;
                        cx.notify();
                    })),
            )
            .child(
                UiButton::new("merge-save-book", l.t("保存书单", "Save Book"), pal)
                    .tone(ButtonTone::Ghost)
                    .disabled(count == 0)
                    .on_click(cx.listener(|wb, _, w, cx| wb.save_book_manifest(w, cx))),
            )
            .child(
                UiButton::new("merge-load-book", l.t("载入书单", "Load Book"), pal)
                    .tone(ButtonTone::Ghost)
                    .on_click(cx.listener(|wb, _, w, cx| wb.pick_book_manifest(w, cx))),
            );
        let mut list = stack().child(actions);
        if count == 0 {
            return list.child(hint(pal,l.t("选择至少两篇文稿。添加文件夹会收集子目录中的 Markdown 文件，可逐篇调整顺序或移除。",
                                    "Select at least two documents. Folders include Markdown files in subfolders. Reorder or remove each chapter here.")));
        }
        list = list.child(hint(
            pal,
            if l.0 {
                format!(
                    "{} · Open tabs include your unsaved edits.",
                    en_count(count, "document", "documents")
                )
            } else {
                format!("共 {count} 篇 · 已打开文稿会使用当前编辑内容，含未保存的更改。")
            },
        ));
        for (i, item) in state
            .entries
            .iter()
            .enumerate()
            .skip(state.page * PAGE)
            .take(PAGE)
        {
            let mut label = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().child(item.title.clone()));
            if let Some(dir) = item.path.as_deref().and_then(Path::parent) {
                label = label.child(hint(pal, display_path(dir)).truncate());
            }
            let reorder =
                |name: &'static str, caption: &'static str, tip: &'static str, other: usize| {
                    UiButton::new((name, i), caption, pal)
                        .scale(ButtonScale::Sm)
                        .tone(ButtonTone::Ghost)
                        .tooltip(tip)
                        .disabled(i == other || other >= count)
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            if i < wb.publish.entries.len() && other < wb.publish.entries.len() {
                                wb.publish.entries.swap(i, other);
                                wb.publish.page = other / PAGE;
                                cx.notify();
                            }
                        }))
                };
            list = list.child(
                row(pal)
                    .child(hint(pal, format!("{:02}", i + 1)).w(px(28.0)))
                    .child(label)
                    .child(reorder(
                        "merge-up",
                        "↑",
                        l.t("上移", "Move up"),
                        i.saturating_sub(1),
                    ))
                    .child(reorder("merge-down", "↓", l.t("下移", "Move down"), i + 1))
                    .child(
                        UiButton::new(("merge-remove", i), "×", pal)
                            .tone(ButtonTone::Ghost)
                            .scale(ButtonScale::Sm)
                            .tooltip(l.t("移除此文稿", "Remove this document"))
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                if i < wb.publish.entries.len() {
                                    wb.publish.entries.remove(i);
                                    wb.publish.page = wb
                                        .publish
                                        .page
                                        .min(wb.publish.entries.len().saturating_sub(1) / PAGE);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        if count > PAGE {
            list = list.child(self.page_controls(count, l, pal, cx));
        }
        list
    }

    fn check_results(&self, l: Labels, pal: Palette, cx: &mut Context<Self>) -> Div {
        let mut list = stack();
        if let Some(checked) = &self.publish.checked {
            let r = &checked.report;
            let count = r.issues.len();
            let summary = if l.0 {
                format!(
                    "{} · {} · {} · {}",
                    en_count(r.headings, "heading", "headings"),
                    en_count(r.images, "image", "images"),
                    en_count(r.links, "link", "links"),
                    en_count(r.formulas, "formula", "formulas")
                )
            } else {
                format!(
                    "{} 个标题 · {} 张图片 · {} 条链接 · {} 个公式",
                    r.headings, r.images, r.links, r.formulas
                )
            };
            list = list.child(hint(pal, summary));
            if count == 0 {
                let msg = if checked.online {
                    l.t("未发现问题。", "No issues found.")
                } else {
                    l.t("本地检查未发现问题。", "Local checks found no issues.")
                };
                list = list.child(UiInlineNotice::new(FeedbackTone::Success, msg, pal));
            } else {
                let msg = if l.0 {
                    format!(
                        "{} to review · Click to locate in source mode.",
                        en_count(count, "item", "items")
                    )
                } else {
                    format!("{count} 处需核对 · 点击可在源码模式中定位。")
                };
                list = list.child(hint(pal, msg));
            }
            for (i, issue) in r
                .issues
                .iter()
                .enumerate()
                .skip(self.publish.page * PAGE)
                .take(PAGE)
            {
                let position = if l.0 {
                    format!("Line {}", issue.line)
                } else {
                    format!("第 {} 行", issue.line)
                };
                let mut desc = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(issue.message.clone());
                if !issue.excerpt.is_empty() {
                    desc = desc.child(hint(pal, issue.excerpt.clone()).truncate());
                }
                let has_fix = issue.fix.is_some();
                let mut issue_row = row(pal)
                    .id(("publish-issue", i))
                    .cursor_pointer()
                    .hover(move |el| el.bg(Palette::hsla(pal.hover)))
                    .child(
                        div()
                            .min_w(px(65.0))
                            .text_color(Palette::hsla(pal.accent))
                            .child(position),
                    )
                    .child(div().flex_1().min_w_0().child(desc))
                    .on_click(cx.listener(move |wb, _, w, cx| wb.jump_to_issue(i, w, cx)));
                if has_fix {
                    issue_row = issue_row.child(
                        UiButton::new(("publish-fix", i), l.t("修复", "Fix"), pal)
                            .scale(ButtonScale::Sm)
                            .tone(ButtonTone::Secondary)
                            .on_click(cx.listener(move |wb, _, w, cx| {
                                cx.stop_propagation();
                                wb.apply_preflight_fix(i, w, cx);
                            })),
                    );
                }
                list = list.child(issue_row);
            }
            if count > PAGE {
                list = list.child(self.page_controls(count, l, pal, cx));
            }
            if r.remote > 0 && !checked.online {
                list=list.child(hint(pal,if l.0 {format!("{} external URLs skipped. Only the online check contacts public HTTP(S) sites.",r.remote)}
                                        else {format!("已跳过 {} 个外部网址。点击「联网检查外链」才会访问公开 HTTP(S) 地址。",r.remote)}));
            }
        }
        list.child(hint(pal,l.t("公式检查涵盖括号、环境和常见缺失参数，最终排版请查看 PDF 预览。",
                                "Formula checks cover braces, environments and common missing arguments. Verify the result in PDF preview.")))
    }

    fn page_controls(&self, count: usize, l: Labels, pal: Palette, cx: &mut Context<Self>) -> Div {
        let pages = count.div_ceil(PAGE);
        let page = self.publish.page;
        toolbar()
            .child(
                UiButton::new("publish-prev", l.t("上一页", "Previous"), pal)
                    .scale(ButtonScale::Sm)
                    .disabled(page == 0)
                    .on_click(cx.listener(|wb, _, _, cx| {
                        wb.publish.page = wb.publish.page.saturating_sub(1);
                        cx.notify();
                    })),
            )
            .child(hint(pal, format!("{} / {pages}", page + 1)))
            .child(
                UiButton::new("publish-next", l.t("下一页", "Next"), pal)
                    .scale(ButtonScale::Sm)
                    .disabled(page + 1 >= pages)
                    .on_click(cx.listener(move |wb, _, _, cx| {
                        wb.publish.page = (wb.publish.page + 1).min(pages - 1);
                        cx.notify();
                    })),
            )
    }
}
