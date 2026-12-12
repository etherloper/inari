//! A scrollbar for a scrolling list, which GPUI doesn't draw by itself.
//! Lay it over the list's right edge (absolutely, in a relative parent)
//! with the list's scroll handle.
//!
//! A slim thumb sits in a wider strip that's easy to hit; over the strip
//! the thumb widens and a faint track shows. The thumb can be dragged, and
//! a click on the track pages towards the pointer.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, ElementId, HitboxBehavior, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Styled, Window, canvas,
    fill, point, px, rgba, size,
};

/// The strip that takes the pointer.
const WIDTH: f32 = 14.0;
/// The thumb at rest, and under the pointer or dragged.
const THIN: f32 = 4.0;
const WIDE: f32 = 8.0;
const MIN_THUMB: f32 = 32.0;
/// Space left at the ends of the track.
const END_GAP: f32 = 3.0;

#[derive(Default)]
struct State {
    /// Where a drag started: the pointer's y and the scroll then.
    drag: Cell<Option<(f32, f32)>>,
    /// The pointer was over the strip when last painted.
    hovered: Cell<bool>,
}

/// Where the thumb sits in `track`, as (top, height, travel, max scroll),
/// or None when everything fits.
fn thumb(track: Bounds<Pixels>, handle: &ScrollHandle) -> Option<(f32, f32, f32, f32)> {
    let max = handle.max_offset().height / px(1.);
    let view = handle.bounds().size.height / px(1.);
    let track_top = track.top() / px(1.) + END_GAP;
    let track_height = track.size.height / px(1.) - END_GAP * 2.0;
    if max <= 0.5 || view <= 0.0 || track_height <= MIN_THUMB {
        return None;
    }
    let height = (track_height * view / (view + max)).clamp(MIN_THUMB, track_height);
    let travel = track_height - height;
    let scrolled = (-handle.offset().y / px(1.)).clamp(0.0, max);
    let top = track_top + travel * scrolled / max;
    Some((top, height, travel, max))
}

fn scroll_to(handle: &ScrollHandle, scrolled: f32, max: f32) {
    let offset = handle.offset();
    handle.set_offset(point(offset.x, px(-scrolled.clamp(0.0, max))));
}

/// The scrollbar for `handle`. `id` keeps its state between frames.
pub(super) fn scrollbar(id: impl Into<ElementId>, handle: ScrollHandle) -> impl IntoElement {
    let id = id.into();
    canvas(
        move |bounds, window: &mut Window, cx: &mut App| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            let state =
                window.use_keyed_state(id, cx, |_, _| Rc::new(State::default())).read(cx).clone();
            (hitbox, state)
        },
        move |track, (hitbox, state), window, _| {
            let Some((top, height, travel, max)) = thumb(track, &handle) else { return };
            let hovered = hitbox.is_hovered(window);
            state.hovered.set(hovered);
            let dragging = state.drag.get().is_some();
            let active = hovered || dragging;
            let right = track.right() / px(1.) - 3.0;
            if active {
                // The track, faintly, so there's somewhere to click.
                let bar = Bounds::new(
                    point(px(right - WIDE), track.top() + px(END_GAP)),
                    size(px(WIDE), track.size.height - px(END_GAP * 2.0)),
                );
                window.paint_quad(fill(bar, rgba(0xffffff0f)).corner_radii(px(WIDE)));
            }
            let width = if active { WIDE } else { THIN };
            let bar = Bounds::new(point(px(right - width), px(top)), size(px(width), px(height)));
            let color = if dragging {
                rgba(0xffffffa6)
            } else if active {
                rgba(0xffffff80)
            } else {
                rgba(0xffffff40)
            };
            window.paint_quad(fill(bar, color).corner_radii(px(width)));

            window.on_mouse_event({
                let (state, handle, hitbox) = (state.clone(), handle.clone(), hitbox.clone());
                move |e: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || e.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let y = e.position.y / px(1.);
                    let scrolled = (-handle.offset().y / px(1.)).clamp(0.0, max);
                    if y < top || y > top + height {
                        // A page towards the pointer, then dragging from there.
                        let page = handle.bounds().size.height / px(1.) * 0.9;
                        let to = if y < top { scrolled - page } else { scrolled + page };
                        scroll_to(&handle, to, max);
                        state.drag.set(Some((y, to.clamp(0.0, max))));
                    } else {
                        state.drag.set(Some((y, scrolled)));
                    }
                    cx.stop_propagation();
                    window.refresh();
                }
            });
            window.on_mouse_event({
                let (state, handle, hitbox) = (state.clone(), handle.clone(), hitbox.clone());
                move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if let Some((start_y, start)) = state.drag.get() {
                        if travel > 0.0 {
                            let moved = e.position.y / px(1.) - start_y;
                            scroll_to(&handle, start + moved / travel * max, max);
                        }
                        cx.stop_propagation();
                        window.refresh();
                    } else if hitbox.is_hovered(window) != state.hovered.get() {
                        // Widen or narrow as the pointer comes and goes.
                        window.refresh();
                    }
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
                if phase == DispatchPhase::Capture && state.drag.take().is_some() {
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .bottom_0()
    .right_0()
    .w(px(WIDTH))
}
