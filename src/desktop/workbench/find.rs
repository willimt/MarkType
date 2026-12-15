//! Find, highlight and replace in source and visual documents.

use super::*;

impl Workbench {
    pub(super) fn open_find(
        &mut self,
        with_replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.find.open {
            self.find.scope = None;
        }
        self.find.open = true;
        self.find.show_replace = with_replace;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            tab.writer
                .update(cx, |w, cx| w.cancel_composition(window, cx));
            let w = tab.writer.read(cx);
            let selected = w.selected_plain_text();
            if self.find.scope.is_none() && !selected.is_empty() && !selected.contains('\n') {
                self.find.query = selected.clone();
                self.find_query_input
                    .update(cx, |inp, cx| inp.set_value(selected, window, cx));
            } else if selected.contains('\n') && self.find.scope.is_none() {
                if w.uses_prose_canvas() {
                    let s = w.prose.selection();
                    self.find.scope = Some((w.prose.revision(), true, s.from()..s.to()));
                } else {
                    let r = w.editor.selection().range();
                    self.find.scope = Some((w.editor.document.revision(), false, r));
                }
            }
        }
        self.refresh_find_matches(cx);
        self.reveal_find_match(cx);
        Self::focus_input(&self.find_query_input, window, cx);
        cx.notify();
    }

    pub(super) fn refresh_find_matches(&mut self, cx: &mut Context<Self>) {
        self.find.clear_results();
        for (i, t) in self.tabs.iter().enumerate() {
            if i != self.active_tab {
                t.writer.update(cx, |v, cx| v.clear_search_highlights(cx));
            }
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let version = tab.search_version(cx);
        self.find.match_version = Some(version);
        let (_, is_prose, cur_rev) = version;
        let extent = tab.search_extent(cx);
        if self.find.stale_scope(is_prose, cur_rev, extent) {
            self.find.regex_error = Some(tr(self.prefs.language, "find.stale_scope"));
            tab.writer.update(cx, |v, cx| v.clear_search_highlights(cx));
            cx.notify();
            return;
        }
        let scope = self.find.scope.as_ref().map(|(_, _, r)| r.clone());
        let opts = self.find.options.clone();
        if extent >= 256 * 1024 && !self.find.query.is_empty() {
            let ticket = std::sync::Arc::new(());
            let current = std::sync::Arc::downgrade(&ticket);
            self.find.pending = Some(ticket);
            tab.writer.update(cx, |v, cx| v.clear_search_highlights(cx));
            cx.spawn(async move |this, cx| {
                // Debounce before copying the source. Each refresh or close drops
                // the previous ticket, even when only the query changed.
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                if current.strong_count() == 0 {
                    return;
                }
                let Ok(Some((doc, source, query))) = this.update(cx, |wb, cx| {
                    let tab = wb.tabs.get(wb.active_tab)?;
                    if !wb.find.open || tab.search_version(cx) != version {
                        return None;
                    }
                    let w = tab.writer.read(cx);
                    Some((
                        is_prose.then(|| w.prose.doc().clone()),
                        if is_prose {
                            String::new()
                        } else {
                            w.markdown_source().to_owned()
                        },
                        wb.find.query.clone(),
                    ))
                }) else {
                    return;
                };
                let worker = current.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let cancelled = || worker.strong_count() == 0;
                        if let Some(doc) = doc {
                            crate::prose_engine::ProseEngine::find_in_doc(
                                &doc,
                                &opts,
                                scope.is_some(),
                                &query,
                                scope,
                                cancelled,
                            )
                        } else {
                            let res = crate::search::find_matches_until(
                                &source,
                                &query,
                                opts,
                                scope.as_ref(),
                                cancelled,
                            );
                            res.error.map_or(Ok(res.matches), Err)
                        }
                    })
                    .await;
                let _ = this.update(cx, |wb, cx| {
                    if current.strong_count() == 0
                        || !wb.find.open
                        || wb.tabs.get(wb.active_tab).map(|t| t.search_version(cx)) != Some(version)
                    {
                        return;
                    }
                    wb.finish_find_matches(result, cx);
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let writer = tab.writer.read(cx);
        let result = if is_prose {
            writer.find_visual_matches_in_scope(&opts, scope.is_some(), &self.find.query, scope)
        } else {
            let res = find_matches(
                writer.markdown_source(),
                &self.find.query,
                opts,
                scope.as_ref(),
            );
            res.error.map_or(Ok(res.matches), Err)
        };
        self.finish_find_matches(result, cx);
    }

    fn finish_find_matches(
        &mut self,
        result: Result<Vec<std::ops::Range<usize>>, String>,
        cx: &mut Context<Self>,
    ) {
        self.find.pending = None;
        match result {
            Ok(matches) => self.find.matches = matches.into(),
            Err(err) => self.find.regex_error = Some(err),
        }
        self.refresh_find_selection(true, cx);
        if let Some(forward) = self.find.step_when_ready.take() {
            self.find.reveal_when_ready = false;
            self.step_find_match(forward, cx);
        } else if std::mem::take(&mut self.find.reveal_when_ready) {
            self.reveal_find_match(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_find_selection(&mut self, ranges_changed: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let writer = tab.writer.read(cx);
        let matches = &self.find.matches;
        self.find.active_match = if writer.uses_prose_canvas() {
            let sel = writer.prose.selection();
            selected_or_next_match(matches, sel.from()..sel.to(), sel.head())
        } else {
            let sel = writer.editor.selection();
            selected_or_next_match(matches, sel.range(), sel.head)
        };
        let active = self.find.active_match.map(|i| matches[i].clone());
        if ranges_changed || active != writer.active_search_match {
            tab.writer.update(cx, |writer, cx| {
                if ranges_changed {
                    writer.search_highlights.clone_from(matches);
                }
                writer.active_search_match = active;
                cx.notify();
            });
        }
    }

    pub(super) fn matches_are_current(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(tab) = self.tabs.get(self.active_tab)
            && self.find.match_version == Some(tab.search_version(cx))
        {
            return self.find.pending.is_none();
        }
        self.refresh_find_matches(cx);
        false
    }

    pub(super) fn step_find_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.matches_are_current(cx) {
            if self.find.pending.is_some() {
                self.find.step_when_ready = Some(forward);
            }
            return;
        }
        if self.find.matches.is_empty() {
            return;
        }
        let cur = self.find.active_match.unwrap_or(0);
        let next = if forward {
            (cur + 1) % self.find.matches.len()
        } else if cur == 0 {
            self.find.matches.len() - 1
        } else {
            cur - 1
        };
        self.find.active_match = Some(next);
        self.reveal_find_match(cx);
    }

    pub(super) fn reveal_find_match(&mut self, cx: &mut Context<Self>) {
        if self.find.pending.is_some() {
            self.find.reveal_when_ready = true;
            return;
        }
        if !self.find.open {
            return;
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Some(target) = self
            .find
            .active_match
            .and_then(|index| self.find.matches.get(index))
            .cloned()
        else {
            return;
        };
        tab.writer.update(cx, |v, cx| {
            if v.uses_prose_canvas() {
                v.active_search_match = Some(target.clone());
                v.select_visual_match_cx(target, cx);
            } else {
                v.select_source_highlight(Some(target), cx);
            }
        });
        cx.notify();
    }

    pub(super) fn replace_current_match(&mut self, cx: &mut Context<Self>) {
        self.replace_find_matches(false, cx);
    }

    pub(super) fn replace_all_matches(&mut self, cx: &mut Context<Self>) {
        self.replace_find_matches(true, cx);
    }

    fn replace_find_matches(&mut self, all: bool, cx: &mut Context<Self>) {
        if !self.matches_are_current(cx) || self.find.matches.is_empty() {
            return;
        }
        let Ok(re) = compile_pattern(&self.find.query, self.find.options.clone()) else {
            return;
        };
        let rep = &self.find.replacement;
        let regex = self.find.options.regex;
        let scope = self.find.scope.as_ref().map(|(_, _, r)| r);
        let tab = &self.tabs[self.active_tab];
        let writer = tab.writer.read(cx);
        if writer.prose.preedit().is_some() || writer.editor.marked_range().is_some() {
            let message = if self.prefs.language.is_english() {
                "Finish composing text before replacing."
            } else {
                "请先完成输入法组词，再执行替换。"
            };
            self.show_toast(FeedbackTone::Info, message, cx);
            return;
        }
        let before = tab.search_extent(cx);
        let matches = if all {
            self.find.matches.as_slice()
        } else {
            let Some(m) = self
                .find
                .active_match
                .and_then(|i| self.find.matches.get(i))
            else {
                return;
            };
            std::slice::from_ref(m)
        };
        let ending = self.prefs.line_ending;
        let result = tab.writer.update(
            cx,
            |v, cx| -> Result<usize, crate::search::ReplacementTooLarge> {
                if v.read_only {
                    return Ok(0);
                }
                if v.uses_prose_canvas() {
                    if v.prose.try_replace_visual_matches(
                        matches,
                        rep,
                        regex.then_some(&re),
                        ending,
                    )? {
                        v.finish_visual_replace_cx(cx);
                        return Ok(matches.len());
                    }
                } else if all {
                    if let Some((out, _, count)) = crate::search::try_replace_scoped_text(
                        v.markdown_source(),
                        &re,
                        rep,
                        regex,
                        scope,
                        ending,
                    )? {
                        let source = v.editor.snapshot();
                        v.replace_source_all_with_baseline_cx(&source.source, &out, cx);
                        return Ok(count);
                    }
                } else {
                    let m = &matches[0];
                    if let Some(expanded) = crate::search::try_expand_scoped_match(
                        &re,
                        v.markdown_source(),
                        scope,
                        m,
                        rep,
                        regex,
                    )? {
                        crate::search::check_single_replacement(
                            v.markdown_source(),
                            m,
                            &expanded,
                            ending,
                        )?;
                        v.replace_source_range_cx(m.clone(), &expanded, cx);
                        return Ok(1);
                    }
                }
                Ok(0)
            },
        );
        let Ok(replaced_n) = result else {
            let message = if self.prefs.language.is_english() {
                "Replacement would exceed the 32 MiB save limit. The document is unchanged."
            } else {
                "替换后文档将超过 32 MiB 保存上限，已保留原文。"
            };
            self.show_toast(FeedbackTone::Error, message, cx);
            return;
        };
        self.find
            .after_replace(before, tab.search_extent(cx), tab.search_version(cx).2);
        self.refresh_find_matches(cx);
        if !all {
            self.reveal_find_match(cx);
        } else if replaced_n > 0 {
            let msg = if self.prefs.language.is_english() {
                format!("Replaced {replaced_n} matches")
            } else {
                format!("已替换 {replaced_n} 处")
            };
            self.show_toast(FeedbackTone::Success, msg, cx);
        }
    }
}
