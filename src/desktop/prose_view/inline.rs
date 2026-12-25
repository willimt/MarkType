//! Inline span extraction, inline/block math rendering, syntax-highlighted code spans, and callouts.

use super::layout::VirtualMarker;
use super::text_element::{StyledSpan, TextBlockElement};
use crate::desktop::assets::icon;
use crate::desktop::theme::Palette;
use crate::desktop::writer::Writer;
use crate::rich_editor::model::Node;
use gpui_kit::{
    component::{
        ActiveTheme, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::*,
    *,
};
use serde_json::Value;

/// Flatten a ProseMirror textblock node's inline children into plain UTF-8 text
/// and matching `StyledSpan`s (handling hardBreak as `\n`).
pub(super) fn collect_inline_spans(node: &Node) -> (String, Vec<StyledSpan>) {
    let mut text = String::new();
    let mut spans = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i);
        if child.is_text() {
            let s = child.text().unwrap_or("");
            if s.is_empty() {
                continue;
            }
            text.push_str(s);
            let mut sp = StyledSpan {
                len: s.len(),
                bold: false,
                italic: false,
                strike: false,
                underline: false,
                code: false,
                math: false,
                math_delim: false,
                syntax_delim: false,
                highlight: false,
                link: false,
                color_override: None,
                bg_override: None,
            };
            for mark in child.marks() {
                match mark.ty().name() {
                    "bold" | "strong" => sp.bold = true,
                    "italic" | "em" => sp.italic = true,
                    "strike" => sp.strike = true,
                    "underline" => sp.underline = true,
                    "code" => sp.code = true,
                    "highlight" => sp.highlight = true,
                    "link" => sp.link = true,
                    "raw" if mark.attrs().get("kind").and_then(Value::as_str) == Some("math") => {
                        sp.math = true;
                    }
                    "textStyle" => {
                        if let Some(hex) = mark
                            .attrs()
                            .get("color")
                            .and_then(Value::as_str)
                            .and_then(parse_hex_rgb)
                        {
                            sp.color_override = Some(hex);
                        }
                        if let Some(hex) = mark
                            .attrs()
                            .get("backgroundColor")
                            .and_then(Value::as_str)
                            .and_then(parse_hex_rgb)
                        {
                            sp.bg_override = Some(hex);
                        }
                    }
                    _ => {}
                }
            }
            if sp.math && s.starts_with('$') && s.ends_with('$') && s.len() >= 3 {
                let delim_len = if s.starts_with("$$") && s.ends_with("$$") && s.len() >= 5 {
                    2
                } else {
                    1
                };
                let mut open = sp.clone();
                open.len = delim_len;
                open.math_delim = true;
                let mut body = sp.clone();
                body.len = s.len() - delim_len * 2;
                let mut close = sp;
                close.len = delim_len;
                close.math_delim = true;
                spans.push(open);
                spans.push(body);
                spans.push(close);
            } else if !sp.math && !sp.code && !sp.link && s.contains('$') {
                push_spans_with_inline_math(s, sp, &mut spans);
            } else {
                spans.push(sp);
            }
        } else {
            // Images render as cards below the paragraph. Reserve one
            // visible-width caret stop per object so hit-testing and candidate
            // bounds use the same UTF-16 positions as the native IME buffer.
            let begin = text.len();
            if child.ty().name() == "hardBreak" {
                text.push('\n');
            } else {
                text.extend(std::iter::repeat_n('\u{2002}', child.node_size()));
            }
            spans.push(StyledSpan {
                len: text.len() - begin,
                bold: false,
                italic: false,
                strike: false,
                underline: false,
                code: false,
                math: false,
                math_delim: false,
                syntax_delim: false,
                highlight: false,
                link: false,
                color_override: None,
                bg_override: None,
            });
        }
    }
    (text, spans)
}

#[::core::prelude::v1::test]
fn inline_object_layout_matches_native_text_offsets() {
    let engine = crate::prose_engine::ProseEngine::from_markdown("甲![图](a.png)🙂\\\n乙");
    let (text, spans) = collect_inline_spans(engine.doc().child(0));
    let (start, end, input) = engine.active_textblock_snapshot().unwrap();
    assert_eq!(text, "甲\u{2002}🙂\n乙");
    assert_eq!(text, input.replace('\u{fffc}', "\u{2002}"));
    assert_eq!(text.encode_utf16().count(), end - start);
    assert_eq!(spans.iter().map(|s| s.len).sum::<usize>(), text.len());
}

pub(in crate::desktop) fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let s = raw.trim().strip_prefix('#')?;
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match s.len() {
        3 => {
            let r = u8::from_str_radix(&s[0..1], 16).ok()? * 0x11;
            let g = u8::from_str_radix(&s[1..2], 16).ok()? * 0x11;
            let b = u8::from_str_radix(&s[2..3], 16).ok()? * 0x11;
            Some(((r as u32) << 16) | ((g as u32) << 8) | (b as u32))
        }
        6 => u32::from_str_radix(s, 16).ok(),
        8 => u32::from_str_radix(&s[..6], 16).ok(),
        _ => None,
    }
}

#[::core::prelude::v1::test]
fn colors_are_checked_before_slicing() {
    assert_eq!(parse_hex_rgb("#红"), None);
    assert_eq!(parse_hex_rgb("#1é"), None);
    assert_eq!(parse_hex_rgb("#12345蓝"), None);
    assert_eq!(parse_hex_rgb("#aBc"), Some(0xAABBCC));
    assert_eq!(parse_hex_rgb("#ff770033"), Some(0xFF7700));
}

/// Split a plain text span around currency-safe inline `$...$` / `$$...$$` math
/// expressions so hand-typed or plain-pasted LaTeX renders live without mutating
/// document bytes.
pub(super) fn push_spans_with_inline_math(s: &str, base: StyledSpan, out: &mut Vec<StyledSpan>) {
    let bytes = s.as_bytes();
    let mut cursor = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' && (i == 0 || bytes[i - 1] != b'\\') {
            let is_double = i + 1 < bytes.len() && bytes[i + 1] == b'$';
            let delim = if is_double { "$$" } else { "$" };
            let dlen = delim.len();
            let search_from = i + dlen;
            if let Some(rel_end) = s[search_from..].find(delim) {
                let inner = &s[search_from..search_from + rel_end];
                let end_idx = search_from + rel_end + dlen;
                let next_digit = s
                    .get(end_idx..)
                    .and_then(|r| r.chars().next())
                    .is_some_and(|c| c.is_ascii_digit());
                let has_tex = inner.contains('\\') || inner.contains('^') || inner.contains('_');
                let valid = !inner.trim().is_empty()
                    && (is_double
                        || (!next_digit
                            && ((!inner.starts_with(char::is_whitespace)
                                && !inner.ends_with(char::is_whitespace))
                                || has_tex)));
                if valid {
                    if i > cursor {
                        let mut before = base.clone();
                        before.len = i - cursor;
                        out.push(before);
                    }
                    let mut open = base.clone();
                    open.len = dlen;
                    open.math = true;
                    open.math_delim = true;
                    let mut body = base.clone();
                    body.len = rel_end;
                    body.math = true;
                    let mut close = base.clone();
                    close.len = dlen;
                    close.math = true;
                    close.math_delim = true;
                    out.push(open);
                    out.push(body);
                    out.push(close);
                    cursor = end_idx;
                    i = end_idx;
                    continue;
                }
            }
        }
        i += 1;
    }
    if cursor < s.len() {
        let mut tail = base;
        tail.len = s.len() - cursor;
        out.push(tail);
    }
}

/// True when an entire paragraph consists solely of a single `$...$` math span
/// (including multi-line `$...\n...$` spans created via the inline-math action).
pub(super) fn is_standalone_math_paragraph(text: &str, runs_spec: &[StyledSpan]) -> bool {
    let trimmed = text.trim();
    if trimmed.len() < 3 || !trimmed.starts_with('$') || !trimmed.ends_with('$') {
        return false;
    }
    let mut off = 0usize;
    let mut saw_math = false;
    for sp in runs_spec {
        let end = (off + sp.len).min(text.len());
        let slice = &text[off..end];
        off = end;
        if sp.math {
            saw_math = true;
        } else if !slice.trim().is_empty() {
            return false;
        }
    }
    saw_math
}

/// Split a non-math prose chunk into small wrappable tokens (words for Latin,
/// short runs/clauses for CJK) so `flex_wrap` wraps naturally alongside inline math.
pub(super) fn split_wrappable_prose(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut cjk_run = 0usize;
    let bytes = s.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        let ch = s[idx..].chars().next().unwrap();
        let clen = ch.len_utf8();
        let next = idx + clen;
        if ch.is_whitespace() {
            if next > start {
                out.push(&s[start..next]);
                start = next;
                cjk_run = 0;
            }
        } else if !ch.is_ascii() {
            cjk_run += 1;
            let is_punct = matches!(
                ch,
                '，' | '。' | '、' | '；' | '：' | '！' | '？' | '）' | '】' | '》' | '」'
            );
            if is_punct || cjk_run >= 4 {
                out.push(&s[start..next]);
                start = next;
                cjk_run = 0;
            }
        } else if cjk_run > 0 {
            out.push(&s[start..idx]);
            start = idx;
            cjk_run = 0;
        }
        idx = next;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Render an unfocused paragraph containing inline `$...$` math spans as a
/// live-rendered prose + 2D math flow. Clicking focuses the paragraph for editing.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_inline_math_paragraph(
    writer: &Writer,
    text: &str,
    runs_spec: &[StyledSpan],
    node_pos: usize,
    font_size: Pixels,
    line_height: Pixels,
    base_weight: FontWeight,
    text_color: Hsla,
    in_table: bool,
    p: Palette,
    cx: &mut Context<Writer>,
) -> AnyElement {
    let effective_prose_font =
        if writer.serif && writer.prose_font == crate::desktop::theme::ProseFontPreset::System {
            crate::desktop::theme::ProseFontPreset::Serif
        } else {
            writer.prose_font
        };
    let prose_font = crate::desktop::theme::resolve_prose_font_preset(
        effective_prose_font,
        &writer.prose_font_family,
        &writer.code_font_family,
        cx,
    );
    let mono_font = crate::desktop::theme::resolve_code_font(&writer.code_font_family, cx);
    let fs_f32 = f32::from(font_size);

    let selected = writer.prose.is_block_selected(node_pos);
    let mut lines: Vec<Vec<AnyElement>> = vec![Vec::new()];
    let mut off = 0usize;
    let mut i = 0usize;
    while i < runs_spec.len() {
        let sp = &runs_spec[i];
        if sp.math {
            let math_start = off;
            while i < runs_spec.len() && runs_spec[i].math {
                off = (off + runs_spec[i].len).min(text.len());
                i += 1;
            }
            let raw_math = &text[math_start..off];
            let ink = sp
                .color_override
                .map(|c| rgb(p.adapt_inline_fg(c)).into())
                .unwrap_or(text_color);
            if let Some(cur) = lines.last_mut() {
                let scroll_id = node_pos.wrapping_mul(10007).wrapping_add(math_start);
                let math_el = crate::desktop::math_preview::render_inline_math(
                    scroll_id, raw_math, fs_f32, ink, cx,
                );
                cur.push(if selected {
                    div()
                        .flex_shrink_0()
                        .rounded(px(3.))
                        .bg(p.selection_bg())
                        .child(math_el)
                        .into_any_element()
                } else {
                    math_el
                });
            }
            continue;
        }

        let end = (off + sp.len).min(text.len());
        let slice = &text[off..end];
        off = end;
        i += 1;

        for (li, part) in slice.split('\n').enumerate() {
            if li > 0 {
                lines.push(Vec::new());
            }
            if part.is_empty() {
                continue;
            }
            let fg: Hsla = if let Some(c) = sp.color_override {
                rgb(p.adapt_inline_fg(c)).into()
            } else if sp.link {
                rgb(p.accent).into()
            } else {
                text_color
            };
            for tok in split_wrappable_prose(part) {
                let mut el = div()
                    .flex_shrink_0()
                    .font_family(if sp.code {
                        mono_font.clone()
                    } else {
                        prose_font.clone()
                    })
                    .text_size(if sp.code {
                        px(fs_f32 * 0.88)
                    } else {
                        font_size
                    })
                    .line_height(line_height)
                    .font_weight(if sp.bold {
                        FontWeight::BOLD
                    } else {
                        base_weight
                    })
                    .text_color(fg)
                    .when(sp.italic, |d| d.italic())
                    .when(sp.underline || sp.link, |d| d.underline())
                    .when(sp.strike, |d| d.line_through());
                if selected {
                    el = el.bg(p.selection_bg());
                } else if sp.code {
                    el = el.px(px(4.)).rounded(px(4.)).bg(Hsla {
                        a: if p.dark { 0.65 } else { 0.80 },
                        ..rgb(p.rail()).into()
                    });
                } else if sp.highlight {
                    el = el
                        .px(px(2.))
                        .rounded(px(3.))
                        .bg(p.highlight_bg_alpha(false));
                } else if let Some(bg) = sp.bg_override {
                    el = el
                        .px(px(2.))
                        .rounded(px(3.))
                        .bg(p.adapt_inline_bg(bg, false));
                }
                if let Some(cur) = lines.last_mut() {
                    cur.push(el.child(tok.to_owned()).into_any_element());
                }
            }
        }
    }

    let mut box_el = div()
        .id(("inline-math-para", node_pos))
        .w_full()
        .py(px(if in_table { 0. } else { 1. }))
        .flex()
        .flex_col()
        .gap(px(2.))
        .when(!writer.read_only, |d| {
            d.cursor_text()
                .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
                .on_click(cx.listener(move |s, _, w, c| {
                    if !s.read_only && s.prose.focus_block(node_pos) {
                        s.caret_placed = true;
                        s.changed(w, c);
                        s.focus(w, c);
                    }
                }))
        });

    for line_items in lines {
        let mut row = div().w_full().flex().flex_row().flex_wrap().items_center();
        for item in line_items {
            row = row.child(item);
        }
        box_el = box_el.child(row);
    }
    box_el.into_any_element()
}

/// Unified LaTeX editor card used for both `$$ ... $$` math blocks and
/// standalone `$ ... $` math paragraphs while actively focused, with syntax
/// highlighting on top and a live 2D rendered preview underneath.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_math_editor_card(
    writer: &Writer,
    block_id: usize,
    node_pos: usize,
    content_start: usize,
    content_end: usize,
    text: String,
    dimmed: bool,
    p: Palette,
    cx: &mut Context<Writer>,
) -> AnyElement {
    let runs_spec = collect_code_spans(writer, block_id, "latex", &text);
    let font_size = px(writer.code_size.clamp(12., 18.));
    let line_height = font_size * 1.62;
    let copied = writer
        .copied_code
        .is_some_and(|(i, t)| i == node_pos && t.elapsed() < std::time::Duration::from_secs(2));
    let inner_trimmed = crate::desktop::math_preview::strip_math_fences(&text);
    let copy_text = if inner_trimmed.is_empty() {
        text.clone()
    } else {
        format!("$$\n{inner_trimmed}\n$$")
    };
    let live_preview =
        crate::desktop::math_preview::render_math_live_preview(writer, &text, node_pos, p, cx);

    div()
        .w_full()
        .my(px(10.))
        .bg(rgb(p.rail()))
        .border_1()
        .border_color(Hsla {
            a: 0.72,
            ..rgb(p.accent).into()
        })
        .rounded(px(9.))
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(32.))
                .px(px(8.))
                .border_b_1()
                .border_color(Hsla {
                    a: 0.50,
                    ..rgb(p.edge()).into()
                })
                .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .px(px(6.))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(p.muted))
                        .font_family(cx.theme().mono_font_family.clone())
                        .child("LaTeX"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            Button::new(("copy-math", node_pos))
                                .ghost()
                                .h(px(24.))
                                .px(px(7.))
                                .rounded(px(5.))
                                .text_size(px(11.5))
                                .text_color(rgb(if copied { p.accent } else { p.muted }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            icon(if copied { "check" } else { "copy" })
                                                .with_size(px(12.5)),
                                        )
                                        .child(if copied {
                                            crate::desktop::editor_i18n::current().copied
                                        } else {
                                            crate::desktop::editor_i18n::current().copy
                                        }),
                                )
                                .on_click(cx.listener(move |s, _, w, c| {
                                    c.write_to_clipboard(ClipboardItem::new_string(
                                        copy_text.clone(),
                                    ));
                                    s.copied_code = Some((node_pos, std::time::Instant::now()));
                                    c.notify();
                                    s.focus(w, c);
                                })),
                        )
                        .when(!writer.read_only, |d| {
                            d.child(
                                Button::new(("continue-math", node_pos))
                                    .ghost()
                                    .h(px(24.))
                                    .px(px(7.))
                                    .rounded(px(5.))
                                    .text_size(px(11.5))
                                    .text_color(rgb(p.muted))
                                    .label(
                                        crate::desktop::editor_i18n::current()
                                            .code_continue_writing,
                                    )
                                    .on_click(cx.listener(move |s, _, w, c| {
                                        if !s.read_only && s.prose.continue_after_block(node_pos) {
                                            s.after_prose_edit(w, c);
                                        }
                                        s.focus(w, c);
                                    })),
                            )
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .px(px(12.))
                .py(px(10.))
                .child(TextBlockElement {
                    writer: cx.entity(),
                    layout: writer.prose_layout.clone(),
                    content_start,
                    content_end,
                    text,
                    virtual_markers: Vec::new(),
                    runs_spec,
                    placeholder: None,
                    font_size,
                    line_height,
                    base_weight: FontWeight::NORMAL,
                    is_code: true,
                    soft_wrap: true,
                    gutter_width: px(0.),
                    dimmed,
                    align: TextAlign::Left,
                    text_color: rgb(p.ink).into(),
                }),
        )
        .child(live_preview)
        .into_any_element()
}

/// Build `StyledSpan`s from `syntect` syntax highlighting for a code block.
pub(super) fn collect_code_spans(
    writer: &Writer,
    block_id: usize,
    lang: &str,
    text: &str,
) -> Vec<StyledSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    let Some(tokens) = writer
        .highlights
        .tokens(block_id, lang, text, writer.palette.dark)
    else {
        return vec![StyledSpan {
            len: text.len(),
            bold: false,
            italic: false,
            strike: false,
            underline: false,
            code: false,
            math: false,
            math_delim: false,
            syntax_delim: false,
            highlight: false,
            link: false,
            color_override: None,
            bg_override: None,
        }];
    };
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for tok in tokens.iter() {
        if tok.range.start > cursor {
            out.push(StyledSpan {
                len: tok.range.start - cursor,
                bold: false,
                italic: false,
                strike: false,
                underline: false,
                code: false,
                math: false,
                math_delim: false,
                syntax_delim: false,
                highlight: false,
                link: false,
                color_override: None,
                bg_override: None,
            });
        }
        if tok.range.end > tok.range.start {
            out.push(StyledSpan {
                len: tok.range.end - tok.range.start,
                bold: tok.bold,
                italic: tok.italic,
                strike: false,
                underline: false,
                code: false,
                math: false,
                math_delim: false,
                syntax_delim: false,
                highlight: false,
                link: false,
                color_override: Some(tok.rgb),
                bg_override: None,
            });
        }
        cursor = tok.range.end;
    }
    if cursor < text.len() {
        out.push(StyledSpan {
            len: text.len() - cursor,
            bold: false,
            italic: false,
            strike: false,
            underline: false,
            code: false,
            math: false,
            math_delim: false,
            syntax_delim: false,
            highlight: false,
            link: false,
            color_override: None,
            bg_override: None,
        });
    }
    out
}

/// Detect GitHub-style Callout prefix inside a blockquote (`[!NOTE]`, `[!TIP]`, `[!WARNING]`, `[!CAUTION]`, `[!IMPORTANT]`).
pub(super) fn detect_callout(node: &Node, p: Palette) -> Option<(&'static str, u32, usize, u8)> {
    let first = node.child_count().gt(&0).then(|| node.child(0))?;
    if first.ty().name() != "paragraph" {
        return None;
    }
    let txt = first.text_content();
    let leading_ws = txt.len() - txt.trim_start().len();
    let trimmed = &txt[leading_ws..];
    let t = crate::desktop::editor_i18n::current();
    let (marker, label, color, kind) = if trimmed.starts_with("[!NOTE]") {
        ("[!NOTE]", t.callout_note, p.info(), 0u8)
    } else if trimmed.starts_with("[!TIP]") {
        ("[!TIP]", t.callout_tip, p.success, 1u8)
    } else if trimmed.starts_with("[!IMPORTANT]") {
        ("[!IMPORTANT]", t.callout_important, p.important(), 2u8)
    } else if trimmed.starts_with("[!WARNING]") {
        ("[!WARNING]", t.callout_warning, p.warning, 3u8)
    } else if trimmed.starts_with("[!CAUTION]") {
        ("[!CAUTION]", t.callout_caution, p.danger, 4u8)
    } else {
        return None;
    };
    let mut skip = leading_ws + marker.len();
    let rest = &txt[skip..];
    if rest.starts_with(['\n', ' ']) {
        skip += 1;
    }
    if txt[..skip].is_ascii() {
        Some((label, color, skip, kind))
    } else {
        None
    }
}

pub(super) fn trim_leading_spans(text: &mut String, spans: &mut Vec<StyledSpan>, skip: usize) {
    if skip == 0 || skip > text.len() || !text.is_char_boundary(skip) {
        return;
    }
    text.drain(..skip);
    let mut rem = skip;
    let mut out = Vec::with_capacity(spans.len());
    for mut sp in spans.drain(..) {
        if rem == 0 {
            out.push(sp);
        } else if sp.len <= rem {
            rem -= sp.len;
        } else {
            sp.len -= rem;
            rem = 0;
            out.push(sp);
        }
    }
    *spans = out;
}

pub(super) struct ActiveInlineSyntax {
    pub(super) caret_rel_u16: usize,
    pub(super) active_mark_names: Vec<String>,
    pub(super) heading_level: Option<u8>,
}

fn truncate_syntax_url(url: &str, max_chars: usize) -> String {
    let mut chars = url.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn canonical_mark_key(name: &str) -> &str {
    match name {
        "strong" => "bold",
        "em" => "italic",
        other => other,
    }
}

fn insert_styled_span(spans: &mut Vec<StyledSpan>, byte_at: usize, new_span: StyledSpan) {
    if new_span.len == 0 {
        return;
    }
    let mut off = 0usize;
    for i in 0..spans.len() {
        let len = spans[i].len;
        if byte_at == off {
            spans.insert(i, new_span);
            return;
        }
        if byte_at > off && byte_at < off + len {
            let left_len = byte_at - off;
            let right_len = len - left_len;
            let mut right = spans[i].clone();
            right.len = right_len;
            spans[i].len = left_len;
            spans.insert(i + 1, new_span);
            spans.insert(i + 2, right);
            return;
        }
        off += len;
    }
    spans.push(new_span);
}

#[derive(Clone)]
struct ChildMarkRun {
    byte_start: usize,
    byte_end: usize,
    u16_start: usize,
    u16_end: usize,
    marks: Vec<(String, Option<String>)>,
}

/// Inject lightweight visual-only Markdown syntax delimiters around the active
/// inline marks and heading prefix at the collapsed caret without mutating the document.
pub(super) fn inject_active_syntax_markers(
    node: &Node,
    text: &mut String,
    spans: &mut Vec<StyledSpan>,
    hide_prefix_bytes: usize,
    ctx: &ActiveInlineSyntax,
) -> Vec<VirtualMarker> {
    if text.is_empty() {
        return Vec::new();
    }

    // (orig_byte, doc_u16, caret_after, order, text, inherit_code, inherit_highlight)
    // At the same orig_byte: closing markers (caret_after = false) come BEFORE opening markers
    // (caret_after = true). Among closes: inner-to-outer (descending depth). Among opens:
    // outer-to-inner (ascending depth, heading prefix outermost at 0).
    let mut ops: Vec<(usize, usize, bool, u8, String, bool, bool)> = Vec::new();

    if let Some(level) = ctx.heading_level
        && (1..=6).contains(&level)
    {
        ops.push((
            0,
            0,
            true,
            0,
            format!("{} ", "#".repeat(level as usize)),
            false,
            false,
        ));
    }

    if !ctx.active_mark_names.is_empty() {
        let mut child_runs: Vec<ChildMarkRun> = Vec::new();
        let mut raw_byte = 0usize;
        let mut vis_byte = 0usize;
        let mut vis_u16 = 0usize;
        for i in 0..node.child_count() {
            let child = node.child(i);
            if child.is_text() {
                let s = child.text().unwrap_or("");
                let s_len = s.len();
                let next_raw = raw_byte + s_len;
                let kept_slice = if next_raw <= hide_prefix_bytes {
                    raw_byte = next_raw;
                    continue;
                } else if raw_byte < hide_prefix_bytes {
                    let skip = hide_prefix_bytes - raw_byte;
                    if !s.is_char_boundary(skip) {
                        raw_byte = next_raw;
                        continue;
                    }
                    &s[skip..]
                } else {
                    s
                };
                if !kept_slice.is_empty() {
                    let b_start = vis_byte;
                    let b_end = b_start + kept_slice.len();
                    let u_start = vis_u16;
                    let u_end = u_start + crate::rich_editor::model::utf16_len(kept_slice);
                    let marks = child
                        .marks()
                        .iter()
                        .map(|m| {
                            let key = canonical_mark_key(m.ty().name()).to_owned();
                            let href = (key == "link").then(|| {
                                m.attrs()
                                    .get("href")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_owned()
                            });
                            (key, href)
                        })
                        .collect();
                    child_runs.push(ChildMarkRun {
                        byte_start: b_start,
                        byte_end: b_end,
                        u16_start: u_start,
                        u16_end: u_end,
                        marks,
                    });
                    vis_byte = b_end;
                    vis_u16 = u_end;
                }
                raw_byte = next_raw;
            } else {
                let inc_bytes = if child.ty().name() == "hardBreak" {
                    1
                } else {
                    "\u{2002}".len() * child.node_size()
                };
                let inc_u16 = child.node_size();
                if raw_byte >= hide_prefix_bytes {
                    vis_byte += inc_bytes;
                    vis_u16 += inc_u16;
                }
                raw_byte += inc_bytes;
            }
        }

        // Nesting order (outer -> inner)
        const NESTING: &[(&str, u8)] = &[
            ("link", 1),
            ("bold", 2),
            ("italic", 3),
            ("strike", 4),
            ("highlight", 5),
            ("code", 6),
        ];

        for &(target, depth) in NESTING {
            let is_active = ctx
                .active_mark_names
                .iter()
                .any(|m| canonical_mark_key(m) == target);
            if !is_active {
                continue;
            }
            // Merge contiguous child runs carrying this mark (and same href for links)
            let mut merged: Vec<(usize, usize, usize, usize, Option<String>)> = Vec::new();
            for run in &child_runs {
                let Some((_, href_opt)) = run.marks.iter().find(|(k, _)| k == target) else {
                    continue;
                };
                if let Some(last) = merged.last_mut()
                    && last.1 == run.byte_start
                    && last.4 == *href_opt
                {
                    last.1 = run.byte_end;
                    last.3 = run.u16_end;
                } else {
                    merged.push((
                        run.byte_start,
                        run.byte_end,
                        run.u16_start,
                        run.u16_end,
                        href_opt.clone(),
                    ));
                }
            }
            let Some((bs, be, us, ue, href_opt)) = merged.into_iter().find(|&(_, _, us, ue, _)| {
                us <= ctx.caret_rel_u16 && ctx.caret_rel_u16 <= ue && ue > us
            }) else {
                continue;
            };
            let (open, close, inherit_code, inherit_highlight) = match target {
                "link" => {
                    let href = href_opt.unwrap_or_default();
                    let shown = truncate_syntax_url(&href, 44);
                    ("[".to_owned(), format!("]({shown})"), false, false)
                }
                "bold" => ("**".to_owned(), "**".to_owned(), false, false),
                "italic" => ("*".to_owned(), "*".to_owned(), false, false),
                "strike" => ("~~".to_owned(), "~~".to_owned(), false, false),
                "highlight" => ("==".to_owned(), "==".to_owned(), false, true),
                "code" => ("`".to_owned(), "`".to_owned(), true, false),
                _ => continue,
            };
            ops.push((bs, us, true, depth, open, inherit_code, inherit_highlight));
            ops.push((be, ue, false, depth, close, inherit_code, inherit_highlight));
        }
    }

    if ops.is_empty() {
        return Vec::new();
    }

    ops.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.2.cmp(&b.2)) // closes (false) before opens (true)
            .then_with(|| {
                if a.2 {
                    a.3.cmp(&b.3) // opens: outer to inner
                } else {
                    b.3.cmp(&a.3) // closes: inner to outer
                }
            })
    });

    let mut markers = Vec::with_capacity(ops.len());
    let mut byte_delta = 0usize;
    for (orig_byte, doc_u16, caret_after, _, delim, inherit_code, inherit_highlight) in ops {
        let disp_at = orig_byte + byte_delta;
        if disp_at > text.len() || !text.is_char_boundary(disp_at) {
            continue;
        }
        let d_len = delim.len();
        text.insert_str(disp_at, &delim);
        insert_styled_span(
            spans,
            disp_at,
            StyledSpan {
                len: d_len,
                bold: false,
                italic: false,
                strike: false,
                underline: false,
                code: inherit_code,
                math: false,
                math_delim: false,
                syntax_delim: true,
                highlight: inherit_highlight,
                link: false,
                color_override: None,
                bg_override: None,
            },
        );
        markers.push(VirtualMarker {
            doc_u16,
            disp_byte_start: disp_at,
            disp_byte_len: d_len,
            caret_after,
        });
        byte_delta += d_len;
    }
    markers
}
