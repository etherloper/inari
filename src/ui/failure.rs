//! When a channel or stream won't play: a card saying why, with a way to try
//! again, and reconnecting by itself when a stream drops partway through.

use std::time::{Duration, Instant};

use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement, SharedString, Styled,
    Task, div, px, rgba,
};

use super::osd::Osd;
use super::prefs::primary_button;
use super::view::icon;
use super::{PlayerView, theme};
use crate::assets::Icon;
use crate::player::is_url;

/// How many times a dropped stream is reopened before giving up.
const RECONNECT_ATTEMPTS: u8 = 3;
/// Playing this long counts as working again: a later drop starts the
/// attempts over.
const STEADY: Duration = Duration::from_secs(30);

/// What the card over the picture says.
pub(super) struct Failure {
    title: SharedString,
    detail: SharedString,
    /// Still trying by itself, rather than given up.
    reconnecting: bool,
}

/// Reconnecting after a drop.
#[derive(Default)]
pub(super) struct Reconnect {
    /// Attempts made since the stream last played steadily.
    attempts: u8,
    /// The next attempt, waiting out its delay.
    task: Option<Task<()>>,
    /// When the stream last loaded, while it's playing.
    loaded_at: Option<Instant>,
}

impl Reconnect {
    pub(super) fn loaded(&mut self) {
        self.loaded_at = Some(Instant::now());
    }

    pub(super) fn starting(&mut self) {
        self.loaded_at = None;
    }
}

impl PlayerView {
    /// A channel or a stream from the network, as opposed to a file.
    fn streaming(&self) -> bool {
        self.tv.is_some() || self.player.as_ref().and_then(|p| p.source()).is_some_and(is_url)
    }

    /// mpv couldn't play (`error`), or a live stream came to an end (None).
    pub(super) fn playback_failed(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.finish_opening(cx);
        if !self.streaming() {
            if let Some(error) = error {
                self.show_osd(
                    Osd::new(Icon::Alert, "Couldn't play this file").value(error).error(),
                    cx,
                );
            }
            return;
        }
        if self.reconnect.task.is_some() {
            return;
        }
        let was_playing = self.reconnect.loaded_at.take();
        if was_playing.is_some_and(|at| at.elapsed() > STEADY) {
            self.reconnect.attempts = 0;
        }
        // A stream that never started gets the card straight away; one
        // that dropped (or is being reconnected) is tried again.
        if was_playing.is_none() && self.reconnect.attempts == 0 {
            self.failure = Some(self.explain(error.as_deref()));
        } else if self.reconnect.attempts >= RECONNECT_ATTEMPTS {
            self.reconnect.attempts = 0;
            let what = self.noun();
            self.failure = Some(Failure {
                title: format!("Lost the {what}").into(),
                detail: format!(
                    "The {what} stopped and didn't come back after {RECONNECT_ATTEMPTS} tries. \
                     The provider's server may be down or busy."
                )
                .into(),
                reconnecting: false,
            });
        } else {
            self.reconnect.attempts += 1;
            let attempt = self.reconnect.attempts;
            self.failure = Some(Failure {
                title: "Reconnecting…".into(),
                detail: format!(
                    "The {} stopped. Trying again ({attempt} of {RECONNECT_ATTEMPTS}).",
                    self.noun()
                )
                .into(),
                reconnecting: true,
            });
            // 2, 4, then 8 seconds.
            let delay = Duration::from_secs(1 << attempt);
            self.reconnect.task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |this, cx| {
                    this.reconnect.task = None;
                    if let Some(player) = this.player.as_mut() {
                        player.reopen();
                    }
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// Playing again: the card goes.
    pub(super) fn playback_recovered(&mut self) {
        self.failure = None;
        self.reconnect.task = None;
        self.reconnect.loaded();
    }

    /// Something else was opened: forget the last one's trouble.
    pub(super) fn clear_failure(&mut self) {
        self.failure = None;
        self.reconnect = Reconnect::default();
    }

    /// Tries the channel or stream again now.
    fn retry(&mut self, cx: &mut Context<Self>) {
        self.clear_failure();
        if self.tv.is_some() {
            self.step_channel(0, cx);
        } else if let Some(player) = self.player.as_mut() {
            player.reopen();
        }
        cx.notify();
    }

    fn noun(&self) -> &'static str {
        if self.tv.is_some() { "channel" } else { "stream" }
    }

    /// mpv's terse reasons, in words a viewer can act on.
    fn explain(&self, error: Option<&str>) -> Failure {
        let what = self.noun();
        let (title, detail) = match error {
            None | Some("loading failed") => (
                format!("This {what} isn't responding"),
                "The server didn't answer or turned the stream away. It may be down or busy, \
                 or the channel may be off the air."
                    .to_owned(),
            ),
            Some("unrecognized file format") => (
                format!("This {what} can't be played"),
                "The server sent something that isn't video. The link may be out of date, or \
                 the subscription may have ended."
                    .to_owned(),
            ),
            Some("no audio or video data played") => (
                "Nothing came through".to_owned(),
                format!("The {what} opened but sent no picture or sound."),
            ),
            Some(other) => (format!("Couldn't play this {what}"), capitalize(other)),
        };
        Failure { title: title.into(), detail: detail.into(), reconnecting: false }
    }

    /// The card over the picture while a channel or stream won't play.
    pub(super) fn failure_card(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let failure = self.failure.as_ref()?;
        let (glyph, label) = if failure.reconnecting {
            (Icon::Refresh, "Try Now")
        } else {
            (Icon::Alert, "Try Again")
        };
        let retry = cx.listener(|this, _, _, cx| this.retry(cx));
        Some(
            div().absolute().inset_0().flex().items_center().justify_center().p_8().child(
                div()
                    .id("failure")
                    .occlude()
                    .max_w(px(380.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .px_6()
                    .py_5()
                    .rounded(px(14.))
                    .bg(rgba(0x1c1c1ef0))
                    .border_1()
                    .border_color(rgba(0xffffff14))
                    .shadow_lg()
                    .text_center()
                    .child(icon(glyph, 28.))
                    .child(
                        div()
                            .mt_1()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(failure.title.clone()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_muted())
                            .child(failure.detail.clone()),
                    )
                    .child(div().mt_2().child(primary_button(
                        "failure-retry",
                        glyph,
                        label,
                        retry,
                    ))),
            ),
        )
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}
