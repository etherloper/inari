//! On-screen notifications ("Volume 80%", "Muted", "+5s", …): a pill at the
//! top of the video with an icon, a label, an optional level meter and a value.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, Context, ElementId, FontWeight, IntoElement, ParentElement,
    SharedString, Styled, div, ease_out_quint, prelude::FluentBuilder, px, relative, svg,
};

use super::{PlayerView, theme};
use crate::assets::Icon;
use crate::player::VOLUME_MAX;

const VISIBLE_FOR: Duration = Duration::from_millis(1400);
const FADE: Duration = Duration::from_millis(160);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Error,
}

#[derive(Clone)]
pub struct Osd {
    icon: Icon,
    /// None for compact notices like volume: icon, meter and value only.
    title: Option<SharedString>,
    value: Option<SharedString>,
    /// 0.0–1.0 fill for a meter (e.g. volume); values above 1.0 show a boost.
    level: Option<f32>,
    tone: Tone,
}

impl Osd {
    pub fn new(icon: Icon, title: impl Into<SharedString>) -> Self {
        Self { icon, title: Some(title.into()), value: None, level: None, tone: Tone::Normal }
    }

    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn error(mut self) -> Self {
        self.tone = Tone::Error;
        self
    }

    pub fn volume(volume: f64, muted: bool) -> Self {
        let compact = |icon, level: f64, value: String| Self {
            icon,
            title: None,
            value: Some(value.into()),
            level: Some(level.max(0.0) as f32),
            tone: Tone::Normal,
        };
        if muted {
            return compact(Icon::VolumeMute, 0.0, "Muted".to_owned());
        }
        let icon = match volume {
            v if v <= 0.0 => Icon::VolumeMute,
            v if v < 50.0 => Icon::VolumeLow,
            _ => Icon::Volume,
        };
        // The meter spans 0–100%; boost above that shows as a second colour.
        compact(icon, volume / 100.0, format!("{volume:.0}%"))
    }
}

/// Fade state of the notification currently on screen.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Entering,
    Leaving,
}

impl PlayerView {
    pub(super) fn show_osd(&mut self, osd: Osd, cx: &mut Context<Self>) {
        // Only fade in when nothing (or a fading-out notice) is showing, so
        // rapid updates like scrolling the volume don't flicker.
        if self.osd.is_none() || self.osd_phase == Phase::Leaving {
            self.osd_generation += 1;
            self.osd_phase = Phase::Entering;
        }
        self.osd = Some(osd);
        self.osd_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(VISIBLE_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.osd_phase = Phase::Leaving;
                this.osd_generation += 1;
                cx.notify();
            });
            cx.background_executor().timer(FADE).await;
            let _ = this.update(cx, |this, cx| {
                if this.osd_phase == Phase::Leaving {
                    this.osd = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Centred in the window; side panes open over it rather than moving it.
    pub(super) fn render_osd(&self) -> Option<impl IntoElement> {
        let osd = self.osd.clone()?;
        let error = osd.tone == Tone::Error;
        let leaving = self.osd_phase == Phase::Leaving;

        let meter = osd.level.map(|level| {
            // The meter spans 0 to the maximum volume; the part above 100% is
            // drawn in red to show it's a boost.
            let span = (VOLUME_MAX / 100.0) as f32;
            let normal = level.min(1.0) / span;
            let boost = (level.min(span) - 1.0).max(0.0) / span;
            div()
                .relative()
                .w(px(88.))
                .h(px(4.))
                .rounded_full()
                .bg(theme::track())
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(relative(normal))
                        .rounded_full()
                        .bg(theme::text()),
                )
                .when(boost > 0.0, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(relative(1.0 / span))
                            .top_0()
                            .h_full()
                            .w(relative(boost))
                            .rounded_r_full()
                            .bg(theme::danger()),
                    )
                })
        });
        let has_meter = meter.is_some();

        // One slim line for every notice: icon, label, meter, value.
        let card = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(14.))
            .pr_4()
            .py(px(10.))
            .max_w(px(520.))
            .rounded_full()
            .bg(theme::panel())
            .border_1()
            .border_color(if error { theme::danger() } else { theme::panel_border() })
            .shadow_lg()
            .child(svg().path(osd.icon.path()).size(px(18.)).flex_none().text_color(if error {
                theme::danger()
            } else {
                theme::text()
            }))
            .children(osd.title.clone().map(|title| {
                div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(title)
            }))
            .children(meter)
            .children(osd.value.clone().map(|value| {
                div()
                    .min_w(px(if has_meter { 40. } else { 0. }))
                    .flex()
                    .justify_end()
                    .text_sm()
                    .truncate()
                    // Beside a label the value is secondary; on its own it's the point.
                    .text_color(if osd.title.is_some() {
                        theme::text_muted()
                    } else {
                        theme::text()
                    })
                    .child(value)
            }));

        Some(
            div()
                .absolute()
                .top(px(24.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(card)
                .with_animation(
                    ElementId::NamedInteger("osd".into(), self.osd_generation),
                    Animation::new(FADE).with_easing(ease_out_quint()),
                    move |el, delta| el.opacity(if leaving { 1.0 - delta } else { delta }),
                ),
        )
    }
}

/// How long the play/pause flash takes to swell and fade.
const FLASH: Duration = Duration::from_millis(600);
const FLASH_FROM: f32 = 64.0;
const FLASH_TO: f32 = 96.0;

impl PlayerView {
    /// Flashes a play or pause symbol in the middle of the picture, like
    /// YouTube does, so a click or key press visibly took effect.
    pub(super) fn flash_play_state(&mut self, glyph: Icon, cx: &mut Context<Self>) {
        self.play_flash = Some(glyph);
        self.play_flash_generation += 1;
        self.play_flash_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |this, cx| {
                this.play_flash = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn render_play_flash(&self) -> Option<impl IntoElement> {
        let glyph = self.play_flash?;
        Some(
            div().absolute().inset_0().flex().items_center().justify_center().child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(gpui::rgba(0x00000080))
                    .child(svg().path(glyph.path()).size(px(30.)).text_color(theme::text()))
                    .with_animation(
                        ElementId::NamedInteger("play-flash".into(), self.play_flash_generation),
                        Animation::new(FLASH).with_easing(ease_out_quint()),
                        |el, delta| {
                            el.size(px(FLASH_FROM + (FLASH_TO - FLASH_FROM) * delta))
                                .opacity(1.0 - delta)
                        },
                    ),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_osd_reflects_mute_and_level() {
        let muted = Osd::volume(80.0, true);
        assert!(muted.title.is_none());
        assert_eq!(muted.value.as_ref().map(AsRef::as_ref), Some("Muted"));
        assert_eq!(muted.level, Some(0.0));

        let loud = Osd::volume(120.0, false);
        assert_eq!(loud.icon, Icon::Volume);
        assert_eq!(loud.value.as_ref().map(AsRef::as_ref), Some("120%"));
        assert!(loud.level.is_some_and(|l| l > 1.0));

        assert_eq!(Osd::volume(30.0, false).icon, Icon::VolumeLow);
    }
}
