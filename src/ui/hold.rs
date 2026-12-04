//! Holding the mouse button at either edge of the picture rewinds or
//! fast-forwards until it's released, like Miru.

use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, Context, FontWeight, IntoElement, ParentElement, Pixels, Styled,
    Window, div, ease_out_quint, px, rgba, svg,
};

use super::{PlayerView, theme};
use crate::assets::Icon;

/// Holding the button this long at an edge starts it.
const HOLD_DELAY: Duration = Duration::from_millis(300);
/// The share of the window's width at each side that responds to a hold.
const HOLD_ZONE: f32 = 0.2;
/// Forward plays at this rate; rewind steps back at it.
const HOLD_SPEED: f64 = 2.0;
/// Rewinding is done in small exact seeks (mpv can't play backwards
/// smoothly), this often.
const REWIND_TICK: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HoldSide {
    Rewind,
    Forward,
}

/// A press at an edge of the picture: once it has lasted `HOLD_DELAY` it
/// becomes `active`.
#[derive(Clone, Copy)]
pub(super) struct Hold {
    side: HoldSide,
    /// Tells this press's timer apart from a later one's.
    epoch: u64,
    active: bool,
    /// Restored on release: rewinding pauses, fast-forwarding plays.
    was_paused: bool,
    speed: f64,
}

impl PlayerView {
    /// A press on the picture. At its left or right edge, holding it
    /// rewinds or fast-forwards at `HOLD_SPEED` until the button is released.
    pub(super) fn start_hold(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        let width = window.viewport_size().width;
        let Some(state) = self.state() else { return };
        let (was_paused, speed) = (state.paused, state.speed);
        if self.panel != super::Panel::None
            || width <= px(0.)
            || state.idle
            || state.duration.unwrap_or(0.0) <= 0.0
        {
            return;
        }
        let at = x / width;
        let side = if at < HOLD_ZONE {
            HoldSide::Rewind
        } else if at > 1.0 - HOLD_ZONE {
            HoldSide::Forward
        } else {
            return;
        };
        self.hold_epoch += 1;
        let epoch = self.hold_epoch;
        self.hold = Some(Hold { side, epoch, active: false, was_paused, speed });
        // Render the window-wide listener that catches the release.
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD_DELAY).await;
            let rewinding = this.update(cx, |view, cx| view.activate_hold(epoch, cx));
            if !matches!(rewinding, Ok(true)) {
                return;
            }
            loop {
                cx.background_executor().timer(REWIND_TICK).await;
                if !matches!(this.update(cx, |view, _| view.rewind_step(epoch)), Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The press has lasted long enough: start. Returns whether it's a
    /// rewind, which then steps back on a timer.
    fn activate_hold(&mut self, epoch: u64, cx: &mut Context<Self>) -> bool {
        let Some(hold) = self.hold.as_mut().filter(|h| h.epoch == epoch) else {
            return false;
        };
        hold.active = true;
        let side = hold.side;
        if let Some(player) = self.player.as_mut() {
            match side {
                HoldSide::Forward => {
                    player.set_speed(HOLD_SPEED);
                    player.set_paused(false);
                }
                // Paused, so each step shows its frame instead of playing on.
                HoldSide::Rewind => player.set_paused(true),
            }
        }
        cx.notify();
        side == HoldSide::Rewind
    }

    /// One step of a rewind; returns whether to keep going.
    fn rewind_step(&mut self, epoch: u64) -> bool {
        if !self.hold.is_some_and(|h| h.epoch == epoch && h.active && h.side == HoldSide::Rewind) {
            return false;
        }
        if let Some(player) = self.player.as_ref()
            && player.state.position.is_some_and(|p| p > 0.0)
        {
            player.seek_relative_exact(-REWIND_TICK.as_secs_f64() * HOLD_SPEED);
        }
        true
    }

    /// The button was released: back to the earlier speed and play state.
    pub(super) fn end_hold(&mut self, cx: &mut Context<Self>) {
        let Some(hold) = self.hold.take() else { return };
        if !hold.active {
            return;
        }
        self.hold_ended_at = Some(Instant::now());
        if let Some(player) = self.player.as_mut() {
            if hold.side == HoldSide::Forward {
                player.set_speed(hold.speed);
            }
            player.set_paused(hold.was_paused);
        }
        cx.notify();
    }

    /// Whether a hold just ended, so the release isn't taken as half of a
    /// double-click.
    pub(super) fn hold_just_ended(&self) -> bool {
        self.hold_ended_at.is_some_and(|at| at.elapsed() < Duration::from_millis(700))
    }

    pub(super) fn holding(&self) -> bool {
        self.hold.is_some()
    }

    /// "2×" with the direction, while a hold is fast-forwarding or rewinding.
    pub(super) fn render_hold_osd(&self) -> Option<impl IntoElement> {
        let hold = self.hold.filter(|h| h.active)?;
        let glyph = match hold.side {
            HoldSide::Rewind => Icon::FastRewind,
            HoldSide::Forward => Icon::FastForward,
        };
        let label =
            div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("{HOLD_SPEED}×"));
        let glyph = svg().path(glyph.path()).size(px(18.)).text_color(theme::text());
        let pill = div()
            .h(px(40.))
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .rounded_full()
            .bg(rgba(0x14141cb3))
            .border_1()
            .border_color(rgba(0xffffff33))
            .shadow(theme::glass_shadow());
        let pill = match hold.side {
            HoldSide::Rewind => pill.child(glyph).child(label),
            HoldSide::Forward => pill.child(label).child(glyph),
        };
        Some(
            div()
                .absolute()
                .top(px(72.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(pill)
                .with_animation(
                    gpui::ElementId::NamedInteger("hold-osd".into(), hold.epoch),
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                    |el, t| el.opacity(t),
                ),
        )
    }
}
