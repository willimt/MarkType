//! Local/remote image resolution, dimension caching, inline badges, image cards, and frontmatter parsing.

use super::bubble_menu::floating_palette;
use crate::desktop::assets::icon;
use crate::desktop::controls::IconButton;
use crate::desktop::media::RemoteImageState;
use crate::desktop::theme::Palette;
use crate::desktop::ui::{ButtonScale, ButtonTone, UiButton};
use crate::desktop::writer::{CardTarget, Changed, ImageCorner, ImageResize, Writer};
use crate::image_size::MAX_IMAGE_WIDTH;
use crate::rich_editor::model::Node;
use gpui_kit::{component::Sizable, prelude::*, *};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const IMAGE_RECHECK: Duration = Duration::from_secs(2);

struct ImageInfo {
    checked: Instant,
    stamp: Option<(u64, Option<SystemTime>)>,
    dimensions: Option<(u32, u32)>,
}

// GPUI caches decoded images by path across all documents and windows.
#[derive(Default)]
struct ImageDimensions(HashMap<PathBuf, ImageInfo>);

impl Global for ImageDimensions {}

impl ImageDimensions {
    /// Returns the layout size and whether GPUI needs a fresh decode.
    fn lookup(&mut self, path: &Path, now: Instant) -> (Option<(u32, u32)>, bool) {
        let previous = self.0.get_mut(path);
        if let Some(info) = &previous
            && now.duration_since(info.checked) < IMAGE_RECHECK
        {
            return (info.dimensions, false);
        }

        let stamp = path.metadata().ok().map(|m| (m.len(), m.modified().ok()));
        if let Some(info) = previous {
            info.checked = now;
            if info.stamp == stamp {
                return (info.dimensions, false);
            }
        } else if self.0.len() >= 256 {
            // Keep active images so large documents don't restart pending loads every frame.
            self.0
                .retain(|_, entry| now.duration_since(entry.checked) < Duration::from_secs(30));
        }

        let dimensions = image::image_dimensions(path)
            .ok()
            .filter(|&(w, h)| w > 0 && h > 0);
        self.0.insert(
            path.to_owned(),
            ImageInfo {
                checked: now,
                stamp,
                dimensions,
            },
        );
        (dimensions, true)
    }
}

fn cached_image_dimensions(cx: &mut App, path: &Path) -> Option<(u32, u32)> {
    let (dimensions, reload) = cx
        .default_global::<ImageDimensions>()
        .lookup(path, Instant::now());
    if reload {
        ImageSource::from(path.to_owned()).remove_asset(cx);
    }
    dimensions.or_else(|| {
        // SVG has no raster header. Reuse the same asynchronous decode as
        // img(), including its viewBox handling, instead of parsing XML here.
        if !path.extension()?.eq_ignore_ascii_case("svg") {
            return None;
        }
        let ImageSource::Resource(resource) = ImageSource::from(path.to_owned()) else {
            return None;
        };
        let image = cx.fetch_asset::<ImgResourceLoader>(&resource)?.ok()?;
        let size = image.size(0).map(|value| {
            (u32::from(value) as f32 / SMOOTH_SVG_SCALE_FACTOR)
                .round()
                .max(1.) as u32
        });
        Some((size.width, size.height))
    })
}

fn fit_image_size(nat: (u32, u32), max_w: f32, max_h: f32, custom_w: Option<f32>) -> (f32, f32) {
    let (nw, nh) = (nat.0 as f32, nat.1 as f32);
    if let Some(cw) = custom_w {
        let w = cw.min(max_w).max(1.);
        let h = w * (nh / nw);
        if h > max_h {
            let s = max_h / h;
            return ((w * s).round().max(1.), max_h.round().max(1.));
        }
        return (w.round(), h.round().max(1.));
    }
    let scale = (max_w / nw).min(max_h / nh).min(1.0);
    ((nw * scale).round().max(1.), (nh * scale).round().max(1.))
}

fn resolve_writer_image(src: &str, writer: &Writer) -> Option<std::path::PathBuf> {
    if !writer.draft_assets.is_empty()
        && let Some(root) = writer.draft_images_dir.as_deref()
        && writer
            .draft_assets
            .contains(&crate::export::decode_image_path(src))
    {
        // Prefer the exact pending asset over a same-named file beside the new document.
        return crate::export::resolve_confined_local_image(src, Some(root));
    }
    resolve_local_image_path(src, writer.base_dir.as_deref())
}

fn resolve_local_image_path(
    src: &str,
    base_dir: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    use std::cell::RefCell;
    const MAX_ENTRIES: usize = 256;

    let trimmed = src.trim();
    if trimmed.is_empty() {
        return None;
    }

    type CacheKey = (Option<std::path::PathBuf>, String);
    type CacheVal = (Instant, Option<std::path::PathBuf>);

    thread_local! {
        static CACHE: RefCell<HashMap<CacheKey, CacheVal>> = RefCell::new(HashMap::new());
    }

    let key = (
        base_dir.map(std::path::Path::to_path_buf),
        trimmed.to_owned(),
    );
    let now = Instant::now();
    if let Some(hit) = CACHE.with(|cell| {
        cell.borrow()
            .get(&key)
            .filter(|(ts, _)| now.duration_since(*ts) < IMAGE_RECHECK)
            .map(|(_, path)| path.clone())
    }) {
        return hit;
    }

    let decoded = crate::export::decode_image_path(trimmed);
    let mut resolved = None;
    for candidate_str in [decoded.as_str(), trimmed] {
        let path = std::path::Path::new(candidate_str);
        let candidate = if path.is_absolute() {
            Some(path.to_path_buf())
        } else {
            base_dir.map(|b| b.join(path))
        };
        if let Some(found) = candidate.filter(|f| f.is_file()) {
            resolved = Some(found);
            break;
        }
    }

    CACHE.with(|cell| {
        let mut map = cell.borrow_mut();
        if !map.contains_key(&key) && map.len() >= MAX_ENTRIES {
            map.clear();
        }
        map.insert(key, (now, resolved.clone()));
    });
    resolved
}

/// Parse simple YAML/TOML `key: value`, `key = value` and list entries
/// for the collapsed Document Properties card (leaving the original bytes intact).
pub(super) fn parse_frontmatter_entries(raw: &str, toml: bool) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed == "+++" || trimmed.starts_with('#') {
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ") {
            let clean = item.trim().trim_matches('"').trim_matches('\'').to_owned();
            if !clean.is_empty()
                && let Some((_, vals)) = out.last_mut()
            {
                vals.push(clean);
            }
            continue;
        }
        let Some((k, v)) = trimmed.split_once(if toml { '=' } else { ':' }) else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            continue;
        }
        let val = v.trim();
        let values = if val.is_empty() {
            Vec::new()
        } else if val.starts_with('[') && val.ends_with(']') {
            val[1..val.len() - 1]
                .split(',')
                .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            vec![val.trim_matches('"').trim_matches('\'').to_owned()]
        };
        out.push((key.to_owned(), values));
    }
    out.retain(|(_, vals)| !vals.is_empty());
    out
}

/// Compact horizontal inline image/badge renderer (e.g., GitHub shields.io
/// badge rows inside `<p><a><img ...></a> ...</p>`), without full-width block
/// wrappers or vertical captions underneath.
pub(in crate::desktop) fn render_inline_badge_image(
    writer: &Writer,
    node: &Node,
    id_seed: usize,
    p: Palette,
    cx: &mut Context<Writer>,
) -> AnyElement {
    let src = node
        .attrs()
        .get("src")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let alt = node
        .attrs()
        .get("alt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let is_http = crate::desktop::media::is_allowed_remote_url(&src);
    let mut ready_path: Option<std::path::PathBuf> = None;
    let mut remote_state: Option<RemoteImageState> = None;

    if is_http {
        if writer.load_remote_images {
            let state = writer.image_cache.state(&src);
            if let RemoteImageState::Ready(ref path) = state {
                ready_path = Some(path.clone());
            } else if matches!(state, RemoteImageState::Idle)
                && writer.image_cache.begin_fetch(&src, false)
            {
                let cache = writer.image_cache.clone();
                let url_for_task = src.clone();
                cx.spawn(async move |this, cx| {
                    let _ = cx
                        .background_executor()
                        .spawn(async move { cache.fetch_blocking(&url_for_task) })
                        .await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            remote_state = Some(state);
        }
    } else {
        ready_path = resolve_writer_image(&src, writer);
    }

    if let Some(path) = ready_path {
        let natural = cached_image_dimensions(cx, &path);
        let (w, h) = match natural {
            Some((nw, nh)) if nh > 0 => {
                let (nw, nh) = (nw as f32, nh as f32);
                let target_h = nh.clamp(16.0, 28.0);
                let target_w = (nw * (target_h / nh)).round().max(16.0);
                (Some(target_w), target_h)
            }
            _ => (None, 20.0),
        };
        let mut el = img(path)
            .h(px(h))
            .object_fit(ObjectFit::Contain)
            .rounded(px(3.));
        if let Some(w) = w {
            el = el.w(px(w)).aspect_ratio(w / h);
        }
        return div()
            .id(("inline-badge", id_seed))
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(el)
            .into_any_element();
    }

    // Compact inline fallback pill (never a 720px-wide error box!)
    let label = if !alt.is_empty() {
        alt
    } else {
        "image".to_owned()
    };
    let is_failed = matches!(remote_state, Some(RemoteImageState::Failed(_)));
    div()
        .id(("inline-badge-fallback", id_seed))
        .flex_shrink_0()
        .h(px(22.))
        .px(px(8.))
        .rounded(px(4.))
        .bg(rgb(p.rail()))
        .border_1()
        .border_color(Hsla {
            a: 0.55,
            ..rgb(if is_failed { p.danger } else { p.edge() }).into()
        })
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(11.))
        .text_color(rgb(if is_failed { p.danger } else { p.muted }))
        .child(label)
        .into_any_element()
}

fn edit_image_button(
    node_pos: usize,
    target: CardTarget,
    p: Palette,
    cx: &Context<Writer>,
) -> impl IntoElement {
    div()
        .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
        .child(
            IconButton::new(
                ("img-edit", node_pos),
                "edit",
                crate::desktop::editor_i18n::current().img_edit_tip,
                p,
            )
            .compact()
            .on_click(cx.listener(move |s, _, _, c| {
                if s.is_prose_mode() && !s.input_blocked && target.resolve(&s.prose).is_some() {
                    c.emit(Changed::EditImage(node_pos));
                }
            })),
        )
}

fn resize_handles(
    card: CardTarget,
    node_pos: usize,
    size: (f32, f32),
    natural: (u32, u32),
    max_width: f32,
    p: Palette,
    cx: &Context<Writer>,
) -> Vec<AnyElement> {
    let mut handles = Vec::with_capacity(4);
    for (id, left, top) in [
        ("img-nw", true, true),
        ("img-ne", false, true),
        ("img-sw", true, false),
        ("img-se", false, false),
    ] {
        let corner = ImageCorner { left, top };
        handles.push(
            div()
                .id((id, node_pos))
                .absolute()
                .size(px(18.))
                .when(left, |d| d.left(px(-9.)))
                .when(!left, |d| d.right(px(-9.)))
                .when(top, |d| d.top(px(-9.)))
                .when(!top, |d| d.bottom(px(-9.)))
                .when(left == top, |d| d.cursor_nwse_resize())
                .when(left != top, |d| d.cursor_nesw_resize())
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(10.))
                        .rounded(px(3.))
                        .border_2()
                        .border_color(rgb(p.accent))
                        .bg(rgb(p.paper)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, event: &MouseDownEvent, w, c| {
                        c.stop_propagation();
                        let drag = ImageResize::new(
                            card,
                            node_pos,
                            corner,
                            event.position,
                            size,
                            natural,
                            max_width,
                        );
                        if drag.valid_for(s) {
                            s.scroll_anim = None;
                            s.dragging = false;
                            s.drag_anchor = None;
                            s.image_resize = Some(drag);
                            s.focus(w, c);
                            c.notify();
                        }
                    }),
                )
                .into_any_element(),
        );
    }
    handles
}

/// Synthetic IDs in a composite HTML preview are never document offsets.
pub(in crate::desktop) enum ImageLocation {
    Document(usize),
    HtmlPreview(usize),
}

pub(in crate::desktop) fn render_image_card(
    writer: &Writer,
    node: &Node,
    location: ImageLocation,
    delete_pos: Option<usize>,
    p: Palette,
    cx: &mut Context<Writer>,
) -> AnyElement {
    let (node_pos, editable) = match location {
        ImageLocation::Document(pos) => (pos, writer.is_prose_mode() && !writer.input_blocked),
        ImageLocation::HtmlPreview(seed) => (seed, false),
    };
    let select_key = delete_pos.unwrap_or(node_pos);
    let card = writer.card_target(select_key);
    let src = node
        .attrs()
        .get("src")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let alt = node
        .attrs()
        .get("alt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let align = node
        .attrs()
        .get("align")
        .and_then(Value::as_str)
        .unwrap_or("left")
        .to_owned();
    let custom_width = node.attrs().get("width").and_then(|v| {
        v.as_u64()
            .or_else(|| {
                v.as_str()
                    .and_then(|s| s.trim().trim_end_matches("px").parse().ok())
            })
            .map(|w| w.clamp(1, u64::from(MAX_IMAGE_WIDTH)) as f32)
    });
    let is_http = crate::desktop::media::is_allowed_remote_url(&src);
    let is_other_remote =
        !is_http && (src.contains("://") || src.starts_with("data:") || src.starts_with("//"));
    let fp = floating_palette(p);

    // Resolve either a local file or a cached remote HTTPS image.
    let mut ready_path: Option<std::path::PathBuf> = None;
    let mut remote_loading = false;
    let mut remote_disabled = false;
    let mut remote_error: Option<String> = None;

    if is_http {
        match writer.image_cache.state(&src) {
            RemoteImageState::Ready(path) => ready_path = Some(path),
            RemoteImageState::Loading => remote_loading = true,
            RemoteImageState::Idle => {
                if writer.load_remote_images {
                    remote_loading = true;
                    let fetch_url = src.clone();
                    let weak = cx.entity().downgrade();
                    cx.defer(move |cx| {
                        let _ =
                            weak.update(cx, |w, cx| w.request_remote_image(fetch_url, false, cx));
                    });
                } else {
                    remote_disabled = true;
                }
            }
            RemoteImageState::Failed(err) => remote_error = Some(err),
        }
    } else if !is_other_remote {
        ready_path = resolve_writer_image(&src, writer);
    }

    if let Some(path) = ready_path {
        let lb_path = path.clone();
        let lb_alt = alt.clone();
        let lb_url = src.clone();
        let is_selected =
            writer.is_prose_mode() && !writer.input_blocked && writer.selected_card == Some(card);
        let resize = writer
            .image_resize
            .filter(|drag| editable && drag.node_pos == node_pos && drag.valid_for(writer));
        let max_w = (writer.prose_column_width() - 4.).max(1.);
        let sel = writer.prose.selection();
        let in_range_selection = !sel.empty() && sel.from() <= node_pos && node_pos < sel.to();
        let highlighted = is_selected || in_range_selection;
        let show_caption = !matches!(
            alt.trim(),
            "" | "图片" | "圖片" | "Image" | "画像" | "이미지"
        );
        let cur_align = align.as_str();
        let actions_bar = (is_selected && resize.is_none()).then(|| {
            let lb_path_btn = path.clone();
            let lb_alt_btn = alt.clone();
            let lb_url_btn = src.clone();
            let copy_url = src.clone();
            let toolbar_top = writer
                .prose_layout
                .borrow()
                .image_bounds
                .iter()
                .find(|(pos, _)| *pos == node_pos)
                .map_or(-44., |(_, bounds)| {
                    let top = f32::from(bounds.top() - writer.scroll.bounds().top());
                    if top >= 44. || bounds.bottom() <= writer.scroll.bounds().top() {
                        -44.
                    } else {
                        (10. - top).max(10.)
                    }
                });
            let make_align_btn = |id_tag: &'static str,
                                  ic: &'static str,
                                  tip: &'static str,
                                  target: Option<&'static str>,
                                  active: bool| {
                IconButton::new((id_tag, node_pos), ic, tip, fp)
                    .compact()
                    .quiet()
                    .active(active)
                    .on_click(cx.listener(move |s, _, w, c| {
                        if s.is_prose_mode()
                            && !s.input_blocked
                            && card.resolve(&s.prose).is_some()
                            && s.prose.set_image_align(node_pos, target)
                        {
                            s.selected_card = Some(s.card_target(select_key));
                            s.after_prose_edit(w, c);
                            s.reveal = false;
                        }
                        s.focus(w, c);
                    }))
            };
            let make_width_btn = |id_tag: &'static str,
                                  label: &'static str,
                                  tip: &'static str,
                                  target: Option<u32>| {
                let active = match (custom_width, target) {
                    (None, None) => true,
                    (Some(cur), Some(t)) => (cur - t as f32).abs() < 24.,
                    _ => false,
                };
                UiButton::new((id_tag, node_pos), label, fp)
                    .tone(if active {
                        ButtonTone::Secondary
                    } else {
                        ButtonTone::Ghost
                    })
                    .scale(ButtonScale::Sm)
                    .tooltip(tip)
                    .on_click(cx.listener(move |s, _, w, c| {
                        if s.is_prose_mode()
                            && !s.input_blocked
                            && card.resolve(&s.prose).is_some()
                            && s.prose.set_image_width(node_pos, target)
                        {
                            s.selected_card = Some(s.card_target(select_key));
                            s.after_prose_edit(w, c);
                            s.reveal = false;
                        }
                        s.focus(w, c);
                    }))
            };

            div()
                .id(("pm-img-actions", node_pos))
                .role(Role::Toolbar)
                .aria_label(crate::desktop::editor_i18n::current().img_toolbar_aria)
                .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
                .absolute()
                .top(px(toolbar_top))
                .occlude()
                .h(px(34.))
                .px(px(6.))
                .rounded(px(9.))
                .bg(rgb(fp.paper))
                .border_1()
                .border_color(rgb(fp.edge()))
                .shadow_md()
                .flex()
                .items_center()
                .gap(px(2.))
                .when(editable, |d| {
                    d.child(edit_image_button(node_pos, card, fp, cx))
                })
                .when(editable && max_w >= 380., |d| {
                    d.child(make_align_btn(
                        "img-align-l",
                        "align-left",
                        crate::desktop::editor_i18n::current().img_align_left,
                        None,
                        cur_align != "center" && cur_align != "right",
                    ))
                    .child(make_align_btn(
                        "img-align-c",
                        "align-center",
                        crate::desktop::editor_i18n::current().img_align_center,
                        Some("center"),
                        cur_align == "center",
                    ))
                    .child(make_align_btn(
                        "img-align-r",
                        "align-right",
                        crate::desktop::editor_i18n::current().img_align_right,
                        Some("right"),
                        cur_align == "right",
                    ))
                    .child(div().w(px(1.)).h(px(16.)).mx(px(3.)).bg(rgb(fp.edge())))
                    .child(make_width_btn(
                        "img-w-sm",
                        crate::desktop::editor_i18n::current().img_size_sm,
                        crate::desktop::editor_i18n::current().img_size_sm_tip,
                        Some(280),
                    ))
                    .child(make_width_btn(
                        "img-w-md",
                        crate::desktop::editor_i18n::current().img_size_md,
                        crate::desktop::editor_i18n::current().img_size_md_tip,
                        Some(480),
                    ))
                    .child(make_width_btn(
                        "img-w-auto",
                        crate::desktop::editor_i18n::current().img_size_orig,
                        crate::desktop::editor_i18n::current().img_size_orig_tip,
                        None,
                    ))
                })
                .child(div().w(px(1.)).h(px(16.)).mx(px(3.)).bg(rgb(fp.edge())))
                .child(
                    IconButton::new(
                        ("img-zoom", node_pos),
                        "focus",
                        crate::desktop::editor_i18n::current().img_zoom_tip,
                        fp,
                    )
                    .compact()
                    .quiet()
                    .on_click(cx.listener(move |_, _, _, c| {
                        c.emit(Changed::Lightbox(
                            crate::desktop::writer::LightboxContent::Image {
                                path: lb_path_btn.clone(),
                                caption: lb_alt_btn.clone(),
                                url: lb_url_btn.clone(),
                            },
                        ));
                    })),
                )
                .child(
                    IconButton::new(
                        ("img-copy", node_pos),
                        "copy",
                        crate::desktop::editor_i18n::current().dlg_copy_image_url,
                        fp,
                    )
                    .compact()
                    .quiet()
                    .on_click(cx.listener(move |_, _, _, c| {
                        c.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                    })),
                )
                .when_some(
                    (!writer.read_only).then_some(delete_pos).flatten(),
                    |d, dpos| {
                        d.child(div().w(px(1.)).h(px(16.)).mx(px(3.)).bg(rgb(fp.edge())))
                            .child(
                                IconButton::new(
                                    ("img-del", node_pos),
                                    "trash",
                                    crate::desktop::editor_i18n::current().img_delete_tip,
                                    fp,
                                )
                                .compact()
                                .quiet()
                                .danger()
                                .on_click(cx.listener(
                                    move |s, _, w, c| {
                                        s.selected_card = None;
                                        if !s.read_only
                                            && card.resolve(&s.prose) == Some(dpos)
                                            && s.prose.delete_block_at(dpos)
                                        {
                                            s.after_prose_edit(w, c);
                                        }
                                        s.focus(w, c);
                                    },
                                )),
                            )
                    },
                )
        });

        let width = resize
            .and_then(|drag| drag.width)
            .map(|w| w as f32)
            .or(custom_width);
        // Automatic sizing keeps tall images compact. An explicit width can
        // enlarge them, subject to the column and a bounded layout height.
        let max_h = if width.is_some() {
            MAX_IMAGE_WIDTH as f32
        } else {
            480.
        };
        let natural = cached_image_dimensions(cx, &path);
        let fitted = natural.map(|nat| fit_image_size(nat, max_w, max_h, width));

        let img_el = match fitted {
            Some((w, h)) => img(ImageSource::from(path))
                .w(px(w))
                .h(px(h))
                // A stale intrinsic aspect ratio can otherwise enlarge the image after layout.
                .aspect_ratio(w / h)
                .rounded(px(6.))
                .object_fit(ObjectFit::Contain),
            None => img(ImageSource::from(path))
                .max_h(px(max_h))
                .max_w_full()
                .when_some(width, |el, w| el.w(px(w)))
                .rounded(px(6.))
                .object_fit(ObjectFit::Contain),
        };

        let mut container = div()
            .id(("pm-img", node_pos))
            .relative()
            .w_full()
            .my(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.));
        container = match cur_align {
            "center" => container.items_center(),
            "right" => container.items_end(),
            _ => container.items_start(),
        };

        let layout = writer.prose_layout.clone();
        return container
            .child(
                div()
                    .id(("pm-img-frame", node_pos))
                    .relative()
                    .when_some(resize.zip(fitted), |frame, (drag, size)| {
                        // A top margin keeps the caption and following blocks
                        // below the fixed bottom edge when pulling a top handle.
                        let (x, y) = drag.preview_offset(size, cur_align);
                        frame.flex_shrink_0().left(px(x)).mt(px(y)).bg(rgb(p.paper))
                    })
                    .max_w_full()
                    .rounded(px(8.))
                    .border_2()
                    .border_color(if highlighted {
                        rgb(p.accent).into()
                    } else {
                        transparent_black()
                    })
                    .child(
                        div()
                            .on_children_prepainted(move |children, _, _| {
                                if let Some(&bounds) = children.first() {
                                    layout.borrow_mut().image_bounds.push((node_pos, bounds));
                                }
                            })
                            .id(("pm-img-hit", node_pos))
                            .when_some(fitted, |d, (w, h)| d.w(px(w)).h(px(h)))
                            .overflow_hidden()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, ev: &MouseDownEvent, w, c| {
                                    c.stop_propagation();
                                    s.slash = None;
                                    if s.read_only || ev.click_count >= 2 {
                                        c.emit(Changed::Lightbox(
                                            crate::desktop::writer::LightboxContent::Image {
                                                path: lb_path.clone(),
                                                caption: lb_alt.clone(),
                                                url: lb_url.clone(),
                                            },
                                        ));
                                    } else {
                                        s.image_resize = None;
                                        s.selected_card = Some(card);
                                        // Anchor history at the selected image. Otherwise undo
                                        // scrolls back to the last text caret, possibly pages away.
                                        // HTML previews use synthetic IDs, never text positions.
                                        let pos = if editable {
                                            node_pos
                                        } else {
                                            s.prose.selection().head()
                                        };
                                        s.prose.set_text_selection(pos, pos);
                                        s.focus(w, c);
                                        c.notify();
                                    }
                                }),
                            )
                            .child(img_el),
                    )
                    .when(in_range_selection, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(5.5))
                                .bg(p.selection_bg()),
                        )
                    })
                    .when_some(
                        fitted.zip(natural).filter(|_| editable && is_selected),
                        |d, (size, natural)| {
                            d.children(resize_handles(card, node_pos, size, natural, max_w, p, cx))
                        },
                    ),
            )
            .when(show_caption, |d| {
                d.child(div().text_size(px(12.)).text_color(rgb(p.muted)).child(alt))
            })
            .children(actions_bar)
            .into_any_element();
    }

    let placeholder = div()
        .id(("pm-img", node_pos))
        .relative()
        .w_full()
        .my(px(12.))
        .p(px(12.))
        .bg(Hsla {
            a: if p.dark { 0.55 } else { 0.65 },
            ..rgb(p.rail()).into()
        })
        .border_1()
        .border_color(Hsla {
            a: 0.60,
            ..rgb(p.edge()).into()
        })
        .rounded(px(10.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .when(editable, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .child(edit_image_button(node_pos, card, p, cx)),
            )
        })
        .gap(px(8.));

    if remote_loading {
        let caption = if alt.is_empty() { src.clone() } else { alt };
        placeholder
            .py(px(28.))
            .child(
                div()
                    .text_color(Hsla {
                        a: 0.65,
                        ..rgb(p.muted).into()
                    })
                    .child(icon("image").with_size(px(22.))),
            )
            .child(
                div()
                    .max_w(px(480.))
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .text_color(rgb(p.ink))
                    .child(caption),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(p.muted))
                    .child(crate::desktop::editor_i18n::current().img_loading_remote),
            )
            .into_any_element()
    } else if remote_disabled {
        let fetch_url = src.clone();
        let caption = if alt.is_empty() { src.clone() } else { alt };
        placeholder
            .py(px(24.))
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(
                div()
                    .text_color(rgb(p.muted))
                    .child(icon("image").with_size(px(20.))),
            )
            .child(
                div()
                    .max_w(px(480.))
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .text_color(rgb(p.ink))
                    .child(caption),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(p.muted))
                    .child(crate::desktop::editor_i18n::current().img_remote_disabled),
            )
            .child(
                UiButton::new(
                    ("img-load-once", node_pos),
                    crate::desktop::editor_i18n::current().img_load_this,
                    p,
                )
                .tone(ButtonTone::Secondary)
                .scale(ButtonScale::Sm)
                .on_click(cx.listener(move |s, _, _, c| {
                    s.request_remote_image(fetch_url.clone(), true, c);
                    c.notify();
                })),
            )
            .into_any_element()
    } else if let Some(err) = remote_error {
        let retry_url = src.clone();
        let copy_url = src.clone();
        let caption = if alt.is_empty() { src.clone() } else { alt };
        placeholder
            .py(px(24.))
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(
                div()
                    .max_w(px(480.))
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .text_color(rgb(p.ink))
                    .child(caption),
            )
            .child(
                div()
                    .max_w(px(520.))
                    .text_size(px(11.5))
                    .text_color(rgb(p.danger))
                    .child(err),
            )
            .child(
                div()
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        UiButton::new(
                            ("img-retry", node_pos),
                            crate::desktop::editor_i18n::current().img_retry_load,
                            p,
                        )
                        .tone(ButtonTone::Secondary)
                        .scale(ButtonScale::Sm)
                        .editor_icon("refresh")
                        .on_click(cx.listener(move |s, _, _, c| {
                            s.request_remote_image(retry_url.clone(), true, c);
                            c.notify();
                        })),
                    )
                    .child(
                        UiButton::new(
                            ("img-copy-err", node_pos),
                            crate::desktop::editor_i18n::current().img_copy_link,
                            p,
                        )
                        .tone(ButtonTone::Ghost)
                        .scale(ButtonScale::Sm)
                        .editor_icon("copy")
                        .on_click(cx.listener(move |_, _, _, c| {
                            c.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                        })),
                    ),
            )
            .into_any_element()
    } else {
        let caption = if alt.is_empty() { src.clone() } else { alt };
        let is_selected =
            !writer.read_only && delete_pos.is_some() && writer.selected_card == Some(card);
        div()
            .w_full()
            .my(px(6.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(7.))
            .bg(rgb(p.rail()))
            .border_1()
            .border_color(if is_selected {
                rgb(p.accent).into()
            } else {
                Hsla {
                    a: 0.50,
                    ..rgb(p.edge()).into()
                }
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .when(editable, |d| {
                d.child(edit_image_button(node_pos, card, p, cx))
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(p.muted))
                            .child(icon("image").with_size(px(15.))),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(p.ink))
                            .truncate()
                            .child(caption),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(p.muted))
                            .truncate()
                            .child(if is_other_remote {
                                crate::desktop::editor_i18n::current().img_unsupported_protocol
                            } else {
                                crate::desktop::editor_i18n::current().img_local_not_found
                            }),
                    ),
            )
            .when_some(
                (!writer.read_only).then_some(delete_pos).flatten(),
                |d, dpos| {
                    d.child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
                            .child(
                                UiButton::new(
                                    ("img-missing-del", node_pos),
                                    crate::desktop::editor_i18n::current().remove,
                                    p,
                                )
                                .tone(ButtonTone::Ghost)
                                .scale(ButtonScale::Sm)
                                .editor_icon("trash")
                                .on_click(cx.listener(
                                    move |s, _, w, c| {
                                        if !s.read_only
                                            && card.resolve(&s.prose) == Some(dpos)
                                            && s.prose.delete_block_at(dpos)
                                        {
                                            s.after_prose_edit(w, c);
                                        }
                                        s.focus(w, c);
                                    },
                                )),
                            ),
                    )
                },
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{IMAGE_RECHECK, ImageDimensions, fit_image_size};
    use std::time::{Duration, Instant};

    #[test]
    fn replacing_an_image_refreshes_dimensions_and_requests_a_new_decode_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("panel.png");
        let mut cache = ImageDimensions::default();
        let start = Instant::now();
        image::GrayImage::new(518, 427).save(&path).unwrap();
        assert_eq!(cache.lookup(&path, start), (Some((518, 427)), true));

        image::GrayImage::new(2280, 1332).save(&path).unwrap();
        assert_eq!(cache.lookup(&path, start), (Some((518, 427)), false));
        let (size, reload) = cache.lookup(&path, start + IMAGE_RECHECK);
        assert!(reload);
        assert_eq!(size, Some((2280, 1332)));
        assert_eq!(
            fit_image_size(size.unwrap(), 756., 480., None),
            (756., 442.)
        );
        assert_eq!(
            cache.lookup(&path, start + IMAGE_RECHECK * 2),
            (size, false)
        );

        // An edit can also leave both the pixel dimensions and file length unchanged.
        let modified = path.metadata().unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified + Duration::from_secs(60))
            .unwrap();
        assert_eq!(cache.lookup(&path, start + IMAGE_RECHECK * 3), (size, true));
    }

    #[test]
    fn custom_image_sizes_always_have_a_valid_layout_ratio() {
        for natural in [(1, 100_000), (100_000, 1)] {
            let (w, h) = fit_image_size(natural, 756., 480., Some(400.));
            assert!((1.0..=400.).contains(&w));
            assert!((1.0..=480.).contains(&h));
        }
    }
}
