//! Anchored, searchable code-block language picker popover.

use super::*;
use crate::desktop::writer::sanitize_code_language;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::scroll::ScrollableElement;

#[derive(Clone, Copy)]
struct CodeLangPreset {
    id: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CodeLangOption {
    pub id: String,
    pub label: String,
    pub custom: bool,
}

const CODE_LANG_PRESETS: &[CodeLangPreset] = &[
    CodeLangPreset {
        id: "",
        name: "Plain Text",
        aliases: &["plain", "text", "txt", "none", "纯文本", "无"],
    },
    CodeLangPreset {
        id: "sh",
        name: "Shell",
        aliases: &["shell", "zsh", "fish", "posix"],
    },
    CodeLangPreset {
        id: "bash",
        name: "Bash",
        aliases: &["shellscript", "shell"],
    },
    CodeLangPreset {
        id: "powershell",
        name: "PowerShell",
        aliases: &["ps1", "pwsh", "ps"],
    },
    CodeLangPreset {
        id: "python",
        name: "Python",
        aliases: &["py", "py3", "python3"],
    },
    CodeLangPreset {
        id: "javascript",
        name: "JavaScript",
        aliases: &["js", "mjs", "cjs", "node", "jsx"],
    },
    CodeLangPreset {
        id: "typescript",
        name: "TypeScript",
        aliases: &["ts", "mts", "cts", "tsx"],
    },
    CodeLangPreset {
        id: "rust",
        name: "Rust",
        aliases: &["rs"],
    },
    CodeLangPreset {
        id: "go",
        name: "Go",
        aliases: &["golang"],
    },
    CodeLangPreset {
        id: "java",
        name: "Java",
        aliases: &[],
    },
    CodeLangPreset {
        id: "c",
        name: "C",
        aliases: &["h"],
    },
    CodeLangPreset {
        id: "cpp",
        name: "C++",
        aliases: &["c++", "cc", "cxx", "hpp"],
    },
    CodeLangPreset {
        id: "csharp",
        name: "C#",
        aliases: &["cs", "c#", "dotnet"],
    },
    CodeLangPreset {
        id: "json",
        name: "JSON",
        aliases: &["jsonc", "json5"],
    },
    CodeLangPreset {
        id: "yaml",
        name: "YAML",
        aliases: &["yml"],
    },
    CodeLangPreset {
        id: "toml",
        name: "TOML",
        aliases: &[],
    },
    CodeLangPreset {
        id: "sql",
        name: "SQL",
        aliases: &["postgres", "postgresql", "mysql", "sqlite"],
    },
    CodeLangPreset {
        id: "html",
        name: "HTML",
        aliases: &["htm", "svg"],
    },
    CodeLangPreset {
        id: "css",
        name: "CSS",
        aliases: &["scss", "sass", "less"],
    },
    CodeLangPreset {
        id: "xml",
        name: "XML",
        aliases: &["xaml", "plist"],
    },
    CodeLangPreset {
        id: "markdown",
        name: "Markdown",
        aliases: &["md", "mdx"],
    },
    CodeLangPreset {
        id: "mermaid",
        name: "Mermaid",
        aliases: &["diagram", "flowchart", "mmd"],
    },
    CodeLangPreset {
        id: "dockerfile",
        name: "Dockerfile",
        aliases: &["docker"],
    },
    CodeLangPreset {
        id: "diff",
        name: "Diff",
        aliases: &["patch"],
    },
    CodeLangPreset {
        id: "ini",
        name: "INI",
        aliases: &["conf", "cfg", "properties", "env"],
    },
    CodeLangPreset {
        id: "nginx",
        name: "Nginx",
        aliases: &[],
    },
    CodeLangPreset {
        id: "http",
        name: "HTTP",
        aliases: &["rest"],
    },
    CodeLangPreset {
        id: "php",
        name: "PHP",
        aliases: &[],
    },
    CodeLangPreset {
        id: "ruby",
        name: "Ruby",
        aliases: &["rb"],
    },
    CodeLangPreset {
        id: "swift",
        name: "Swift",
        aliases: &[],
    },
    CodeLangPreset {
        id: "kotlin",
        name: "Kotlin",
        aliases: &["kt", "kts"],
    },
    CodeLangPreset {
        id: "lua",
        name: "Lua",
        aliases: &[],
    },
    CodeLangPreset {
        id: "latex",
        name: "LaTeX",
        aliases: &["tex"],
    },
    CodeLangPreset {
        id: "typst",
        name: "Typst",
        aliases: &["typ"],
    },
    CodeLangPreset {
        id: "makefile",
        name: "Makefile",
        aliases: &["make", "mk"],
    },
    CodeLangPreset {
        id: "graphql",
        name: "GraphQL",
        aliases: &["gql"],
    },
    CodeLangPreset {
        id: "protobuf",
        name: "Protobuf",
        aliases: &["proto"],
    },
];

fn preset_label(preset: &CodeLangPreset, english: bool) -> String {
    if preset.id.is_empty() {
        if english {
            "Plain Text".to_owned()
        } else {
            "纯文本".to_owned()
        }
    } else {
        preset.name.to_owned()
    }
}

pub(super) fn filter_code_languages(
    query: &str,
    current: &str,
    english: bool,
) -> Vec<CodeLangOption> {
    let q = sanitize_code_language(query);
    let current_clean = sanitize_code_language(current);
    if q.is_empty() {
        let mut out = Vec::with_capacity(CODE_LANG_PRESETS.len() + 1);
        let cur_in_presets = current_clean.is_empty()
            || CODE_LANG_PRESETS
                .iter()
                .any(|p| p.id.eq_ignore_ascii_case(&current_clean));
        for (idx, preset) in CODE_LANG_PRESETS.iter().enumerate() {
            out.push(CodeLangOption {
                id: preset.id.to_owned(),
                label: preset_label(preset, english),
                custom: false,
            });
            if idx == 0 && !cur_in_presets {
                out.push(CodeLangOption {
                    id: current_clean.clone(),
                    label: current_clean.clone(),
                    custom: true,
                });
            }
        }
        return out;
    }

    let q_l = q.to_lowercase();
    let mut scored: Vec<(u8, usize, &CodeLangPreset)> = Vec::new();
    for (idx, preset) in CODE_LANG_PRESETS.iter().enumerate() {
        let id_l = preset.id.to_ascii_lowercase();
        let name_l = preset.name.to_ascii_lowercase();
        let rank = if (!preset.id.is_empty() && id_l == q_l)
            || (preset.id.is_empty()
                && (name_l == q_l || preset.aliases.iter().any(|a| a.to_lowercase() == q_l)))
        {
            Some(0)
        } else if name_l == q_l || preset.aliases.iter().any(|a| a.to_lowercase() == q_l) {
            Some(1)
        } else if !preset.id.is_empty() && id_l.starts_with(&q_l) {
            Some(2)
        } else if name_l.starts_with(&q_l)
            || preset
                .aliases
                .iter()
                .any(|a| a.to_lowercase().starts_with(&q_l))
        {
            Some(3)
        } else if id_l.contains(&q_l)
            || name_l.contains(&q_l)
            || preset
                .aliases
                .iter()
                .any(|a| a.to_lowercase().contains(&q_l))
        {
            Some(4)
        } else {
            None
        };
        if let Some(r) = rank {
            scored.push((r, idx, preset));
        }
    }
    scored.sort_by_key(|(r, idx, _)| (*r, *idx));

    let has_exact_id = scored
        .iter()
        .any(|(_, _, p)| !p.id.is_empty() && p.id.eq_ignore_ascii_case(&q));
    let mut out: Vec<CodeLangOption> = scored
        .into_iter()
        .map(|(_, _, p)| CodeLangOption {
            id: p.id.to_owned(),
            label: preset_label(p, english),
            custom: false,
        })
        .collect();
    if !has_exact_id {
        out.push(CodeLangOption {
            id: q.clone(),
            label: if english {
                format!("Use \"{q}\"")
            } else {
                format!("使用 \"{q}\"")
            },
            custom: true,
        });
    }
    out
}

fn initial_selection(query: &str, current: &str) -> usize {
    if !sanitize_code_language(query).is_empty() {
        return 0;
    }
    let current = sanitize_code_language(current);
    // Non-preset languages (including aliases) appear directly below Plain Text.
    CODE_LANG_PRESETS
        .iter()
        .position(|preset| preset.id.eq_ignore_ascii_case(&current))
        .unwrap_or(1)
}

impl Workbench {
    pub(super) fn reset_code_language_selection(&mut self, cx: &App) {
        let OverlayKind::CodeLanguage { current, .. } = &self.overlay else {
            return;
        };
        self.code_lang_selected =
            initial_selection(&self.code_lang_input.read(cx).value(), current);
        self.code_lang_scroll
            .scroll_to_item(self.code_lang_selected);
    }

    pub(super) fn open_code_language_picker(
        &mut self,
        writer_id: gpui_kit::EntityId,
        node_pos: usize,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|t| t.writer.entity_id() == writer_id) else {
            return;
        };
        if tab.writer.read(cx).read_only {
            return;
        }
        let current = tab
            .writer
            .read(cx)
            .code_language_at(node_pos)
            .unwrap_or_default();
        self.code_lang_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.code_lang_input_needs_focus = true;
        self.overlay = OverlayKind::CodeLanguage {
            writer_id,
            node_pos,
            anchor,
            current,
        };
        self.reset_code_language_selection(cx);
        cx.notify();
    }

    pub(super) fn apply_code_language(
        &mut self,
        writer_id: gpui_kit::EntityId,
        node_pos: usize,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = OverlayKind::None;
        if let Some(tab) = self.tabs.iter().find(|t| t.writer.entity_id() == writer_id) {
            tab.writer.update(cx, |v, cx| {
                if let Some(original) = v.code_language_at(node_pos)
                    && !sanitize_code_language(&original).eq_ignore_ascii_case(language)
                {
                    v.set_code_language(node_pos, language, window, cx);
                } else {
                    v.focus(window, cx);
                }
            });
        }
        cx.notify();
    }

    pub(super) fn handle_code_lang_key(
        &mut self,
        ev: &KeyDownEvent,
        writer_id: gpui_kit::EntityId,
        node_pos: usize,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let english = self.prefs.language.is_english();
        let query = self.code_lang_input.read(cx).value().to_string();
        let rows = filter_code_languages(&query, current, english);
        let count = rows.len();
        match ev.keystroke.key.as_str() {
            "escape" => {
                self.overlay = OverlayKind::None;
                self.focus_tab(self.active_tab, window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "up" if count > 0 => {
                let cur = self.code_lang_selected.min(count - 1);
                self.code_lang_selected = if cur == 0 { count - 1 } else { cur - 1 };
                self.code_lang_scroll
                    .scroll_to_item(self.code_lang_selected);
                cx.stop_propagation();
                cx.notify();
            }
            "down" if count > 0 => {
                let cur = self.code_lang_selected.min(count - 1);
                self.code_lang_selected = (cur + 1) % count;
                self.code_lang_scroll
                    .scroll_to_item(self.code_lang_selected);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" | "return" => {
                if let Some(row) = rows.get(self.code_lang_selected.min(count.saturating_sub(1))) {
                    let lang_id = row.id.clone();
                    cx.stop_propagation();
                    self.apply_code_language(writer_id, node_pos, &lang_id, window, cx);
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_code_language_picker(
        &self,
        writer_id: gpui_kit::EntityId,
        node_pos: usize,
        anchor: Point<Pixels>,
        current: &str,
        vp_w: f32,
        vp_h: f32,
        pal: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let english = self.prefs.language.is_english();
        let query = self.code_lang_input.read(cx).value().to_string();
        let rows = filter_code_languages(&query, current, english);
        let selected = self.code_lang_selected.min(rows.len().saturating_sub(1));
        let mono_font = cx.theme().mono_font_family.clone();

        const CARD_W: f32 = 256.0;
        const CARD_EST_H: f32 = 310.0;
        let left = f32::from(anchor.x).clamp(12.0, (vp_w - CARD_W - 12.0).max(12.0));
        let top = menu_origin(f32::from(anchor.y) + 14.0, vp_h, CARD_EST_H);
        let current_clean = sanitize_code_language(current);

        let mut list = div()
            .id("code-lang-list")
            .w_full()
            .max_h(px(240.0))
            .overflow_y_scroll()
            .track_scroll(&self.code_lang_scroll)
            .p(px(5.0))
            .flex()
            .flex_col()
            .gap(px(1.0));

        for (idx, row) in rows.into_iter().enumerate() {
            let is_selected = idx == selected;
            let is_current = if row.id.is_empty() {
                current_clean.is_empty()
            } else {
                row.id.eq_ignore_ascii_case(&current_clean)
            };
            let row_id = row.id.clone();
            let ent = cx.entity();
            let label_color = if is_current {
                Palette::hsla(pal.text_on_tint(pal.accent))
            } else {
                Palette::hsla(pal.ink)
            };
            let bg = if is_selected {
                pal.accent_soft_alpha(if pal.dark { 0.24 } else { 0.14 })
            } else {
                transparent_black()
            };
            list = list.child(
                div()
                    .id(("code-lang-opt", idx))
                    .w_full()
                    .h(px(30.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .rounded(px(RADIUS_MD - 1.0))
                    .cursor_pointer()
                    .bg(bg)
                    .hover(move |s| {
                        s.bg(if is_selected {
                            bg
                        } else {
                            Palette::hsla(pal.hover)
                        })
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(if is_current {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(label_color)
                            .child(row.label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(!row.id.is_empty() && !row.custom, |d| {
                                d.child(
                                    div()
                                        .font_family(mono_font.clone())
                                        .text_size(px(12.0))
                                        .text_color(Palette::hsla(pal.quiet_text()))
                                        .child(row.id.clone()),
                                )
                            })
                            .when(is_current, |d| {
                                d.child(
                                    div()
                                        .text_color(Palette::hsla(pal.accent))
                                        .child(icon("check").with_size(px(12.5))),
                                )
                            }),
                    )
                    .on_click(move |_, w, cx| {
                        ent.update(cx, |wb, cx| {
                            wb.apply_code_language(writer_id, node_pos, &row_id, w, cx);
                        });
                    }),
            );
        }

        let card = div()
            .id("code-lang-popover")
            .occlude()
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(CARD_W))
            .bg(rgb(pal.paper))
            .border_1()
            .border_color(Palette::hsla_alpha(pal.edge(), 0.9))
            .rounded(px(RADIUS_LG))
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(7.0))
                    .border_b_1()
                    .border_color(Palette::hsla_alpha(pal.edge(), 0.55))
                    .child(UiTextField::new(&self.code_lang_input)),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(list)
                    .vertical_scrollbar(&self.code_lang_scroll),
            );

        div()
            .id("code-lang-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, _, w, cx| {
                    wb.overlay = OverlayKind::None;
                    wb.focus_tab(wb.active_tab, w, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|wb, _, w, cx| {
                    wb.overlay = OverlayKind::None;
                    wb.focus_tab(wb.active_tab, w, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|wb, _, w, cx| {
                    wb.overlay = OverlayKind::None;
                    wb.focus_tab(wb.active_tab, w, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_newlines_and_backticks() {
        assert_eq!(sanitize_code_language("  python\nmalicious"), "python");
        assert_eq!(sanitize_code_language("sh\r\necho hi"), "sh");
        assert_eq!(sanitize_code_language("js```html"), "js");
        assert_eq!(sanitize_code_language("   "), "");
    }

    #[test]
    fn empty_query_lists_presets_and_keeps_custom_current() {
        let opts = filter_code_languages("", "zig", false);
        assert_eq!(opts[0].id, "");
        assert_eq!(opts[0].label, "纯文本");
        assert_eq!(opts[1].id, "zig");
        assert!(opts[1].custom);
        assert!(opts.iter().any(|o| o.id == "sh"));
    }

    #[test]
    fn empty_and_cleared_queries_start_at_the_existing_language() {
        for current in CODE_LANG_PRESETS
            .iter()
            .map(|p| p.id)
            .chain(["zig", "Py", "TSX", "GraphQL", "rs"])
        {
            for query in ["", "  "] {
                let rows = filter_code_languages(query, current, true);
                assert!(
                    rows[initial_selection(query, current)]
                        .id
                        .eq_ignore_ascii_case(current)
                );
            }
            assert_eq!(initial_selection("cpp", current), 0);
        }
    }

    #[test]
    fn alias_matching_and_custom_fallback() {
        let py = filter_code_languages("py", "", true);
        assert_eq!(py[0].id, "python");

        let cpp = filter_code_languages("c++", "", true);
        assert_eq!(cpp[0].id, "cpp");

        let sh = filter_code_languages("sh", "", true);
        assert_eq!(sh[0].id, "sh");
        assert!(!sh.iter().any(|o| o.custom));

        let zig = filter_code_languages("zig", "", false);
        assert_eq!(zig.len(), 1);
        assert_eq!(zig[0].id, "zig");
        assert!(zig[0].custom);
        assert_eq!(zig[0].label, "使用 \"zig\"");
    }
}
