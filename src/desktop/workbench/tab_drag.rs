//! Dragging previews an insertion point. Only a drop on this window's strip
//! changes the document order, so cancellation needs no rollback.
use super::*;
use gpui_kit::{SharedString, Stateful, WeakEntity};

#[derive(Clone)]
pub(super) struct TabDrag {
    owner: WeakEntity<Workbench>,
    id: usize,
}

struct Preview {
    drag: TabDrag,
    offset: Point<Pixels>,
    pal: Palette,
    label: SharedString,
    font_size: f32,
    scroll_pending: bool,
    _activation: Subscription,
    _escape: Subscription,
}

pub(super) fn draggable(
    pill: Stateful<Div>,
    id: usize,
    label: SharedString,
    font_size: f32,
    pal: Palette,
    cx: &Context<Workbench>,
) -> Stateful<Div> {
    let drag = TabDrag {
        owner: cx.weak_entity(),
        id,
    };
    pill.on_drag(drag, move |drag, offset, window, cx| {
        let source = window.window_handle();
        let initial = drag.owner.upgrade().map(|wb| {
            let scroll = &wb.read(cx).tab_scroll;
            (scroll.clone(), scroll.offset())
        });
        cx.new(|cx| Preview {
            drag: drag.clone(),
            offset,
            pal,
            label: label.clone(),
            font_size,
            scroll_pending: false,
            _activation: cx.observe_window_activation(window, |_, w, cx| {
                if !w.is_window_active() {
                    cx.stop_active_drag(w);
                }
            }),
            // Escape is bound to editor actions, which run before key-down listeners.
            // Intercept it only in the source window for the lifetime of this preview.
            _escape: cx.intercept_keystrokes(move |event, w, cx| {
                if event.keystroke.key == "escape"
                    && w.window_handle() == source
                    && cx.stop_active_drag(w)
                {
                    if let Some((handle, offset)) = &initial {
                        handle.set_offset(*offset);
                    }
                    cx.stop_propagation();
                }
            }),
        })
    })
}

#[derive(Debug, PartialEq)]
struct TabMove {
    from: usize,
    to: usize,
    marker: Pixels,
}

// The gap is measured before removing the source. Prefer swapping at the
// center of a neighbor, allowing for the separator and pointer rounding.
fn insertion(
    from: usize,
    pinned: usize,
    x: Pixels,
    bounds: impl Iterator<Item = gpui_kit::Bounds<Pixels>>,
) -> Option<TabMove> {
    let mut slot = 0;
    let mut marker = px(0.);
    for (i, b) in bounds.enumerate() {
        let midpoint = b.center().x + if i < from { px(3.) } else { px(-3.) };
        if x < midpoint {
            marker = b.left();
            break;
        }
        slot = i + 1;
        marker = b.right();
    }
    let to = slot - usize::from(slot > from);
    (from != to && (from < pinned) == (to < pinned)).then_some(TabMove { from, to, marker })
}

impl Workbench {
    fn tab_insertion(&self, id: usize, pos: Point<Pixels>) -> Option<TabMove> {
        let scroll = &self.tab_scroll;
        if !scroll.bounds().contains(&pos)
            || scroll.children_count() != self.tabs.len()
            || self.overlay != OverlayKind::None
        {
            return None;
        }
        let from = self.tab_index(id)?;
        let x = pos.x - scroll.offset().x;
        let bounds = (0..self.tabs.len()).filter_map(|i| scroll.bounds_for_item(i));
        insertion(from, self.tools.pinned.len(), x, bounds)
    }

    pub(super) fn drop_tab(&mut self, drag: &TabDrag, w: &mut Window, cx: &mut Context<Self>) {
        if drag.owner != cx.entity() {
            return;
        }
        let Some(TabMove { from, to, .. }) = self.tab_insertion(drag.id, w.mouse_position()) else {
            return;
        };
        let active = self.tabs[self.active_tab].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active_tab = self
            .tab_index(active)
            .expect("reordering preserves every tab");
        self.tab_scroll.scroll_to_item(to);
        self.dirty_since.get_or_insert_with(Instant::now);
        cx.notify();
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut layer = div().relative();
        let Some(owner) = self.drag.owner.upgrade() else {
            return layer;
        };
        let wb = owner.read(cx);
        let Some(idx) = wb.tab_index(self.drag.id) else {
            return layer;
        };
        let mouse = window.mouse_position();
        let scroll = &wb.tab_scroll;
        let bar = scroll.bounds();
        let origin = mouse - self.offset;
        // Paint over the strip. Adding a child to it would change scroll indices.
        if let Some(target) = wb.tab_insertion(self.drag.id, mouse) {
            let x = (target.marker + scroll.offset().x).clamp(bar.left(), bar.right());
            layer = layer.child(
                div()
                    .absolute()
                    .left(x - origin.x - px(1.))
                    .top(bar.top() - origin.y + px(6.))
                    .w(px(2.))
                    .h(bar.size.height - px(12.))
                    .rounded_full()
                    .bg(rgb(self.pal.accent)),
            );
        }
        if !self.scroll_pending
            && wb.overlay == OverlayKind::None
            && scroll_target(scroll, mouse, Duration::from_millis(16)).is_some()
        {
            self.scroll_pending = true;
            let scroll = scroll.clone();
            let preview = cx.weak_entity();
            let start = cx.background_executor().now();
            window.on_next_frame(move |w, cx| {
                let _ = preview.update(cx, |preview, cx| {
                    preview.scroll_pending = false;
                    let dt = cx.background_executor().now().duration_since(start);
                    if cx.has_active_drag()
                        && let Some(next) = scroll_target(&scroll, w.mouse_position(), dt)
                    {
                        scroll.set_offset(next);
                        w.refresh();
                    }
                });
            });
        }

        // GPUI measures drag previews at minimum content size. Give the label
        // its tab's width so that short names don't collapse to one character.
        let width = scroll
            .bounds_for_item(idx)
            .map_or(px(160.), |b| b.size.width);
        let left = (mouse.x - px(16.))
            .min(window.viewport_size().width - width - px(4.))
            .max(px(4.));
        let top = (mouse.y + px(14.)).max(bar.bottom() + px(3.));
        layer.child(
            div()
                .absolute()
                .left(left - origin.x)
                .top(top - origin.y)
                .w(width)
                .truncate()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(self.pal.accent))
                .shadow_md()
                .bg(rgb(self.pal.paper))
                .text_color(rgb(self.pal.ink))
                .text_size(px(self.font_size))
                .px(px(12.))
                .py(px(6.))
                .child(self.label.clone()),
        )
    }
}

fn scroll_target(
    scroll: &ScrollHandle,
    mouse: Point<Pixels>,
    dt: Duration,
) -> Option<Point<Pixels>> {
    let bar = scroll.bounds();
    if !bar.contains(&mouse) {
        return None;
    }
    let offset = scroll.offset();
    let dx = edge_scroll(mouse.x - bar.left(), bar.size.width, dt);
    let next = (offset.x + dx).clamp(-scroll.max_offset().x, px(0.));
    (next != offset.x).then_some(point(next, offset.y))
}

// Positive offsets reveal tabs to the left. Ease in near either edge.
fn edge_scroll(x: Pixels, width: Pixels, dt: Duration) -> Pixels {
    let edge = px(32.).min(width / 2.);
    // Match the old 60 Hz speed on high-refresh displays. Limit jumps after a stall.
    let distance = (edge - x).max(px(0.)) - (x - (width - edge)).max(px(0.));
    distance * (21. * dt.as_secs_f32().min(0.05))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, size};

    // Deliberately unequal widths with a nonzero origin, as with an open sidebar.
    fn target(from: usize, pinned: usize, x: f32) -> Option<(usize, Pixels)> {
        let bounds = [(80., 120.), (200., 200.), (400., 140.), (540., 160.)]
            .into_iter()
            .map(|(left, width)| Bounds::new(point(px(left), px(0.)), size(px(width), px(42.))));
        insertion(from, pinned, px(x), bounds).map(|m| (m.to, m.marker))
    }

    #[test]
    fn insertion_uses_the_nearest_gap_and_accounts_for_removal() {
        assert_eq!(target(0, 0, 420.), Some((1, px(400.))));
        assert_eq!(target(0, 0, 520.), Some((2, px(540.))));
        assert_eq!(target(0, 0, 700.), Some((3, px(700.))));
        assert_eq!(target(3, 0, 80.), Some((0, px(80.))));
        assert_eq!(target(3, 0, 210.), Some((1, px(200.))));
        assert_eq!(target(3, 0, 390.), Some((2, px(400.))));
    }

    #[test]
    fn adjacent_centers_swap_but_both_gaps_beside_the_source_are_noops() {
        assert_eq!(target(1, 0, 470.), Some((2, px(540.))));
        assert_eq!(target(1, 0, 469.5), Some((2, px(540.))));
        assert_eq!(target(2, 0, 300.), Some((1, px(200.))));
        assert_eq!(target(2, 0, 300.5), Some((1, px(200.))));
        for x in [200., 300., 400.] {
            assert_eq!(target(1, 0, x), None);
        }
    }

    #[test]
    fn pinned_and_regular_tabs_reorder_within_their_groups() {
        assert_eq!(target(0, 2, 400.), Some((1, px(400.))));
        assert_eq!(target(3, 2, 400.), Some((2, px(400.))));
        assert_eq!(target(1, 2, 700.), None);
        assert_eq!(target(3, 2, 80.), None);
        assert_eq!(target(3, 4, 80.), Some((0, px(80.))));
    }

    #[test]
    fn scrolling_accelerates_at_the_edges_and_stops_in_the_middle() {
        for width in [48., 500.] {
            let dx = |x| edge_scroll(px(x), px(width), Duration::from_millis(16));
            assert_eq!(dx(width / 2.), px(0.));
            assert!(dx(0.) > dx(12.) && dx(12.) > px(0.));
            assert_eq!(dx(width - 12.), -dx(12.));
        }
    }

    #[test]
    fn scroll_distance_depends_on_elapsed_time_and_caps_long_frames() {
        let dx = |seconds| edge_scroll(px(8.), px(400.), Duration::from_secs_f32(seconds));
        assert!((dx(1. / 60.) * 60. - dx(1. / 144.) * 144.).abs() < px(0.01));
        assert_eq!(dx(1.), dx(0.05));
    }
}
