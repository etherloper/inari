//! A slim scrollbar for a scrolling list, which GPUI doesn't draw by
//! itself. Lay it over the list's right edge (absolutely, in a relative
//! parent) with the list's scroll handle; the thumb can be dragged and the
//! track clicked to jump.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, ElementId, HitboxBehavior, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Styled, Window, canvas,
    fill, point, px, rgba, size,
};

const WIDTH: f32 = 10.0;
const MIN_THUMB: f32 = 28.0;

/// Where the thumb sits in `track`, and how far it can travel, or None
/// when everything fits.
fn thumb(track: Bounds<Pixels>, handle: &ScrollHandle) -> Option<(Bounds<Pixels>, f32, f32)> {
    let max = handle.max_offset().height / px(1.);
    let view = handle.bounds().size.height / px(1.);
    let track_height = track.size.height / px(1.);
    if max <= 0.5 || view <= 0.0 || track_height <= MIN_THUMB {
        return None;
    }
    let height = (track_height * view / (view + max)).clamp(MIN_THUMB, track_height);
    let travel = track_height - height;
    let scrolled = (-handle.offset().y / px(1.)).clamp(0.0, max);
    let top = track.top() / px(1.) + travel * scrolled / max;
    let bounds = Bounds::new(point(track.left(), px(top)), size(track.size.width, px(height)));
    Some((bounds, travel, max))
}

fn scroll_to(handle: &ScrollHandle, scrolled: f32, max: f32) {
    let offset = handle.offset();
    handle.set_offset(point(offset.x, px(-scrolled.clamp(0.0, max))));
}

/// The scrollbar for `handle`. `id` keeps its drag between frames.
pub(super) fn scrollbar(id: impl Into<ElementId>, handle: ScrollHandle) -> impl IntoElement {
    let id = id.into();
    canvas(
        move |bounds, window: &mut Window, cx: &mut App| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            // Where a drag started: the pointer's y and the scroll then.
            let drag = window
                .use_keyed_state(id, cx, |_, _| Rc::new(Cell::new(None::<(f32, f32)>)))
                .read(cx)
                .clone();
            (hitbox, drag)
        },
        move |track, (hitbox, drag), window, _| {
            let Some((thumb_bounds, travel, max)) = thumb(track, &handle) else { return };
            let active = drag.get().is_some() || hitbox.is_hovered(window);
            let inset = if active { 2.0 } else { 3.0 };
            let bar = Bounds::new(
                point(thumb_bounds.left() + px(inset), thumb_bounds.top() + px(2.)),
                size(thumb_bounds.size.width - px(inset * 2.0), thumb_bounds.size.height - px(4.)),
            );
            let color = if active { rgba(0xffffff80) } else { rgba(0xffffff38) };
            window.paint_quad(fill(bar, color).corner_radii(px(WIDTH)));

            window.on_mouse_event({
                let (drag, handle, hitbox) = (drag.clone(), handle.clone(), hitbox.clone());
                move |e: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || e.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let y = e.position.y / px(1.);
                    let scrolled = -handle.offset().y / px(1.);
                    if !thumb_bounds.contains(&e.position) && travel > 0.0 {
                        // A click on the track brings the thumb's middle there.
                        let top =
                            y - thumb_bounds.size.height / px(1.) / 2.0 - track.top() / px(1.);
                        let to = top / travel * max;
                        scroll_to(&handle, to, max);
                        drag.set(Some((y, to.clamp(0.0, max))));
                    } else {
                        drag.set(Some((y, scrolled)));
                    }
                    cx.stop_propagation();
                    window.refresh();
                }
            });
            window.on_mouse_event({
                let (drag, handle) = (drag.clone(), handle.clone());
                move |e: &MouseMoveEvent, phase, window, cx| {
                    let Some((start_y, start)) = drag.get() else { return };
                    if phase != DispatchPhase::Capture || travel <= 0.0 {
                        return;
                    }
                    let moved = e.position.y / px(1.) - start_y;
                    scroll_to(&handle, start + moved / travel * max, max);
                    cx.stop_propagation();
                    window.refresh();
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, _| {
                if phase == DispatchPhase::Capture && drag.take().is_some() {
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
