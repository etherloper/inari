//! The control docks and their seek bar.
//!
//! Two styles, picked in Settings → Controls:
//! - Bar: a shadow rising from the bottom edge with the title, frosted round
//!   buttons, a full-width seek bar split at chapter marks and the times.
//! - Floating: IINA-like. A rounded panel above the video (see `floating`).
//!
//! Both share the seek bar, which shows chapters as separate segments and
//! names the chapter under the pointer in its hover tooltip.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, Div, ElementId, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, canvas, div, ease_in_out,
    ease_out_quint, linear_color_stop, linear_gradient, prelude::FluentBuilder, px, relative, rgba,
    svg,
};

use super::view::{icon, icon_button};
use super::{Drag, Osd, Panel, PlayerView, SettingsPage, theme};
use crate::assets::Icon;
use crate::player::{PlayerState, TrackKind, chapter_segments, format_time};
use crate::settings::{DockStyle, Settings};

/// Distance from the window's bottom edge to the top of each dock, so other
/// things (subtitles, the quick settings menu) can stay clear of it.
pub(super) fn dock_height(style: DockStyle) -> f32 {
    match style {
        // Button row, seek bar and times, with the gaps and padding around them.
        DockStyle::Bar => {
            BAR_BOTTOM + TIME_ROW_HEIGHT + BAR_GAP + BAR_SEEK_HEIGHT + BAR_GAP + TOP_ROW_HEIGHT
        }
        DockStyle::Floating => 16.0 + 92.0,
    }
}

/// Side margin of the bar dock, shared by the menus that open above it.
pub(super) const BAR_EDGE: f32 = 32.0;
const BAR_BOTTOM: f32 = 18.0;
const BAR_GAP: f32 = 8.0;
const BAR_SEEK_HEIGHT: f32 = 22.0;
const FLOATING_SEEK_HEIGHT: f32 = 18.0;
const TIME_ROW_HEIGHT: f32 = 20.0;
const GLASS_BUTTON: f32 = 44.0;
/// The chapter and title lines, which stand taller than the buttons beside them.
const TOP_ROW_HEIGHT: f32 = 50.0;
const SCRIM_HEIGHT: f32 = 240.0;
/// The bar's volume drawer: padding, slider, gap and level readout.
const VOLUME_SLIDER_WIDTH: f32 = 104.0;
const VOLUME_READOUT_WIDTH: f32 = 24.0;
const VOLUME_DRAWER_WIDTH: f32 = 10.0 + VOLUME_SLIDER_WIDTH + 10.0 + VOLUME_READOUT_WIDTH + 14.0;
const VOLUME_REVEAL: Duration = Duration::from_millis(260);
const SEGMENT_GROW: Duration = Duration::from_millis(140);

fn seek_height(style: DockStyle) -> f32 {
    match style {
        DockStyle::Bar => BAR_SEEK_HEIGHT,
        DockStyle::Floating => FLOATING_SEEK_HEIGHT,
    }
}

/// A round frosted-glass button. Selected ones turn solid white, with a
/// dark glyph, for "this is on" or "this menu is open".
fn glass_button(id: &'static str, glyph: Icon, size: f32, selected: bool) -> Stateful<Div> {
    let group = SharedString::from(format!("glass-{id}"));
    let ink = if selected { theme::on_active() } else { theme::text() };
    div()
        .id(id)
        .group(group.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .overflow_hidden()
        .bg(if selected { theme::active() } else { theme::glass() })
        .border_1()
        .border_color(theme::glass_rim())
        .shadow(theme::glass_shadow())
        .cursor_pointer()
        .when(!selected, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .bg(theme::glass_wash())
                    .group_hover(group, |s| s.bg(theme::glass_wash_hover())),
            )
        })
        .child(svg().path(glyph.path()).relative().size(px(size * 0.42)).text_color(ink))
}

impl PlayerView {
    pub(super) fn dock_style(cx: &Context<Self>) -> DockStyle {
        cx.global::<Settings>().dock_style
    }

    /// The seek bar: a track split into one segment per chapter, a played
    /// fill, a lighter fill up to the pointer, and a tooltip with the time and
    /// chapter under the pointer.
    pub(super) fn seek_bar(
        &self,
        state: &PlayerState,
        style: DockStyle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let progress = self.seek_preview.unwrap_or_else(|| state.progress());
        let bounds = self.seek_bounds.clone();
        let duration = state.duration.unwrap_or(0.0);
        let seekable = duration > 0.0;
        let segments = chapter_segments(&state.chapters, duration);
        let chaptered = segments.len() > 1;
        let hover = self.seek_hover.filter(|_| seekable);
        let active = hover.is_some() || self.drag == Some(Drag::Seek);
        let bar = style == DockStyle::Bar;
        let hit = seek_height(style);
        // Bar: the track thickens a little under the pointer, and the hovered
        // chapter grows taller so it reads as the one you'd land in.
        let (rest, grown, track_height) =
            if bar { (if active { 6.0 } else { 5.0 }, 11.0, 12.0) } else { (4.0, 4.0, 7.0) };
        let (preview_color, fill_color) = if bar {
            (rgba(0xffffff33), theme::text())
        } else {
            (rgba(0xffffff40), theme::active())
        };

        let track = div().relative().w_full().h(px(track_height)).children(
            segments.iter().enumerate().map(|(i, &(start, end))| {
                let span = end - start;
                let fill = ((progress - start) / span).clamp(0.0, 1.0);
                let hover_fill = hover.map_or(0.0, |h| ((h - start) / span).clamp(0.0, 1.0));
                let hovered = bar && chaptered && hover.is_some_and(|h| h >= start && h < end);
                let last = i + 1 == segments.len();
                let segment = div()
                    .relative()
                    .w_full()
                    .h(px(rest))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(theme::track())
                    .when(hover_fill > 0.0, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .h_full()
                                .w(relative(hover_fill))
                                .bg(preview_color),
                        )
                    })
                    .child(
                        div().absolute().left_0().top_0().h_full().w(relative(fill)).bg(fill_color),
                    );
                let segment = if hovered {
                    segment
                        .with_animation(
                            ElementId::named_usize("seek-segment-grow", i),
                            Animation::new(SEGMENT_GROW).with_easing(ease_out_quint()),
                            move |el, t| el.h(px(rest + (grown - rest) * t)),
                        )
                        .into_any_element()
                } else {
                    segment.into_any_element()
                };
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(start))
                    .w(relative(span))
                    // The gap between chapters.
                    .when(!last, |el| el.pr(px(if bar { 3. } else { 2. })))
                    .flex()
                    .items_center()
                    .child(segment)
            }),
        );

        let tooltip = hover.map(|fraction| {
            let time = f64::from(fraction) * duration;
            let chapter = state.chapter_at(time).and_then(|c| c.title.clone());
            let width = if bar { 160.0 } else { 180.0 };
            let card = if bar {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .max_w(px(width))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .bg(rgba(0x14141ce6))
                    .border_1()
                    .border_color(rgba(0xffffff33))
                    .shadow(theme::glass_shadow())
                    .child(
                        div().text_sm().font_weight(FontWeight::SEMIBOLD).child(format_time(time)),
                    )
                    .children(chapter.map(|title| {
                        div()
                            .max_w_full()
                            .truncate()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child(title)
                    }))
            } else {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .max_w(px(width))
                    .px_2()
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(theme::panel())
                    .text_xs()
                    .children(chapter.map(|title| {
                        div().max_w_full().truncate().font_weight(FontWeight::MEDIUM).child(title)
                    }))
                    .child(format_time(time))
            };
            div()
                .absolute()
                .bottom(px(hit + if bar { 4.0 } else { 6.0 }))
                .left(relative(fraction))
                .ml(px(-width / 2.0))
                .w(px(width))
                .flex()
                .justify_center()
                .child(card)
        });

        // Floating: the knob is always there. Bar: it appears on hover.
        let show_knob = seekable && (!bar || active);
        let knob = if bar { 16.0 } else { 13.0 };
        div()
            .id("seek")
            .relative()
            .flex_1()
            .h(px(hit))
            .flex()
            .items_center()
            .when(seekable, |el| el.cursor_pointer())
            .child(canvas(move |b, _, _| bounds.set(b), |_, (), _, _| {}).absolute().size_full())
            .child(track)
            .when(show_knob, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(relative(progress))
                        .ml(px(-knob / 2.0))
                        .size(px(knob))
                        .rounded_full()
                        .bg(gpui::white())
                        .shadow_md(),
                )
            })
            .children(tooltip)
            .when(seekable, |el| {
                el.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        this.start_drag(Drag::Seek, e.position, cx)
                    }),
                )
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    this.seek_hover = Some(Self::fraction_in(&this.seek_bounds, e.position));
                    cx.notify();
                }))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !hovered {
                        this.seek_hover = None;
                        cx.notify();
                    }
                }))
            })
    }

    pub(super) fn volume_slider(
        &self,
        state: &PlayerState,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let level = if state.muted { 0.0 } else { (state.volume / 100.0).clamp(0.0, 1.0) as f32 };
        let bounds = self.volume_bounds.clone();
        let knob = if self.drag == Some(Drag::Volume) { 16.0 } else { 14.0 };
        div()
            .id("volume")
            .w(px(width))
            .h(px(24.))
            // Room for the handle at either end of the track.
            .px(px(7.))
            .cursor_pointer()
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .items_center()
                    // The track's own bounds, so the handle's centre maps to the level.
                    .child(
                        canvas(move |b, _, _| bounds.set(b), |_, (), _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(5.))
                            .rounded_full()
                            .bg(rgba(0xffffff2e))
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .h_full()
                                    .w(relative(level))
                                    .rounded_full()
                                    .bg(theme::text()),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px((24.0 - knob) / 2.0))
                            .left(relative(level))
                            .ml(px(-knob / 2.0))
                            .size(px(knob))
                            .rounded_full()
                            .bg(gpui::white())
                            .shadow_md(),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.start_drag(Drag::Volume, e.position, cx);
                }),
            )
    }

    /// Notes when the bar's volume drawer should open or close, restarting
    /// its slide. It stays open while the pointer is over the volume pill,
    /// and while the slider is being dragged.
    pub(super) fn track_volume_reveal(&mut self) {
        let open = self.hovering_volume || self.drag == Some(Drag::Volume);
        if open != self.volume_open {
            self.volume_open = open;
            self.volume_generation += 1;
            self.volume_changed = Some(std::time::Instant::now());
        }
    }

    /// The volume pill's drawer: a slider and the level as a number, sliding
    /// out beside the speaker button.
    fn volume_drawer(&self, state: &PlayerState, cx: &mut Context<Self>) -> AnyElement {
        let open = self.volume_open;
        let level = if state.muted { 0.0 } else { state.volume.round() };
        let drawer = div().relative().flex_none().h_full().overflow_hidden().child(
            div()
                .flex_none()
                .w(px(VOLUME_DRAWER_WIDTH))
                .h_full()
                .pl(px(10.))
                .pr(px(14.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(self.volume_slider(state, VOLUME_SLIDER_WIDTH, cx))
                .child(
                    div()
                        .flex_none()
                        .w(px(VOLUME_READOUT_WIDTH))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text_muted())
                        .child(format!("{level}")),
                ),
        );
        let sliding = self.volume_changed.is_some_and(|at| at.elapsed() < VOLUME_REVEAL);
        if !sliding {
            // At rest, open or closed: nothing to animate.
            let width = if open { VOLUME_DRAWER_WIDTH } else { 0.0 };
            return drawer.w(px(width)).into_any_element();
        }
        drawer
            .with_animation(
                ElementId::NamedInteger("volume-reveal".into(), self.volume_generation),
                Animation::new(VOLUME_REVEAL).with_easing(ease_in_out),
                move |el, delta| {
                    let shown = if open { delta } else { 1.0 - delta };
                    el.w(px(VOLUME_DRAWER_WIDTH * shown)).opacity(shown)
                },
            )
            .into_any_element()
    }

    /// A frosted pill matching the round buttons beside it. At rest it's the
    /// speaker (mute) button; hovering widens it to show a slider and level.
    fn volume_pill(&self, state: &PlayerState, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("volume-group")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(GLASS_BUTTON))
            .p(px(3.))
            .rounded_full()
            .overflow_hidden()
            .bg(theme::glass())
            .border_1()
            .border_color(theme::glass_rim())
            .shadow(theme::glass_shadow())
            .child(div().absolute().inset_0().rounded_full().bg(if self.volume_open {
                rgba(0xe6e6f033)
            } else {
                theme::glass_wash()
            }))
            .child(
                div()
                    .id("mute")
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(36.))
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff1f)))
                    .child(icon(Self::volume_icon(state), 18.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_mute(&super::ToggleMute, window, cx)
                    })),
            )
            .child(self.volume_drawer(state, cx))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovering_volume = *hovered;
                cx.notify();
            }))
    }

    pub(super) fn volume_icon(state: &PlayerState) -> Icon {
        if state.muted || state.volume <= 0.0 {
            Icon::VolumeMute
        } else if state.volume < 50.0 {
            Icon::VolumeLow
        } else {
            Icon::Volume
        }
    }

    /// The time under the seek bar's right end: the length, or the time left
    /// when that's turned on. Clicking flips it.
    fn end_time(&self, shown: f64, duration: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.show_remaining && duration > 0.0 {
            format!("−{}", format_time(duration - shown))
        } else {
            format_time(duration)
        };
        div()
            .id("time")
            .flex_none()
            .px(px(6.))
            .mr(px(-6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xffffff14)))
            .child(label)
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_remaining = !this.show_remaining;
                cx.notify();
            }))
    }

    /// The bar dock: title and buttons, the seek bar, then the times.
    pub(super) fn bar_controls(
        &self,
        state: &PlayerState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let fullscreen = window.is_fullscreen();
        let has_playlist = state.playlist.len() > 1;
        let has_subtitles = state.tracks_of(TrackKind::Subtitle).next().is_some();
        let subtitles_on = has_subtitles
            && state.sub_visible
            && state.tracks_of(TrackKind::Subtitle).any(|t| t.selected);
        let duration = state.duration.unwrap_or(0.0);
        let position =
            self.seek_preview.map_or(state.position.unwrap_or(0.0), |f| f64::from(f) * duration);
        let chapter = state.chapter_at(position).and_then(|c| c.title.clone());
        let title = state.media_title.clone().unwrap_or_default();
        let chapters_open =
            self.panel == Panel::Tracks && self.settings_page == SettingsPage::Chapters;

        let heading = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .children(chapter.map(|chapter| {
                // Opens the chapter list in the settings menu.
                div()
                    .id("chapter")
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .text_sm()
                    .text_color(rgba(0xffffffb3))
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::text()))
                    .when(chapters_open, |el| el.text_color(theme::text()))
                    .child(div().min_w_0().truncate().child(chapter))
                    .child(icon(Icon::ChevronRight, 14.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_settings_page(SettingsPage::Chapters, cx)
                    }))
            }))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_size(px(22.))
                    .line_height(px(30.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(div().min_w_0().truncate().child(title)),
            );

        let top_row = div()
            .flex()
            .items_end()
            .gap_3()
            .child(heading)
            .when(has_playlist, |el| {
                el.child(glass_button("next", Icon::SkipNext, GLASS_BUTTON, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.with_player(cx, |p| {
                            p.playlist_next();
                            None
                        });
                    }),
                ))
            })
            .child(self.volume_pill(state, cx))
            .when(has_subtitles, |el| {
                el.child(
                    glass_button("subtitles", Icon::Subtitles, GLASS_BUTTON, subtitles_on)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.with_player(cx, |p| {
                                p.toggle_sub_visibility();
                                let value = if p.state.sub_visible { "Shown" } else { "Hidden" };
                                Some(Osd::new(Icon::Subtitles, "Subtitles").value(value))
                            });
                        })),
                )
            })
            .child(
                glass_button("tracks", Icon::Settings, GLASS_BUTTON, self.panel == Panel::Tracks)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Tracks, cx))),
            )
            .child(
                glass_button(
                    "playlist",
                    Icon::Playlist,
                    GLASS_BUTTON,
                    self.panel == Panel::Playlist,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Playlist, cx))),
            )
            .child(
                glass_button(
                    "fullscreen",
                    if fullscreen { Icon::FullscreenExit } else { Icon::Fullscreen },
                    GLASS_BUTTON,
                    false,
                )
                .on_click(|_, window, _| window.toggle_fullscreen()),
            );

        let times = div()
            .h(px(TIME_ROW_HEIGHT))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgba(0xffffffcc))
            .child(format_time(position))
            .child(self.end_time(position, duration, cx));

        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            // A shadow rising from the bottom edge keeps white controls
            // readable over bright video. It's paint only, not a click target.
            .child(div().absolute().bottom_0().left_0().right_0().h(px(SCRIM_HEIGHT)).bg(
                linear_gradient(
                    0.,
                    linear_color_stop(rgba(0x000000d9), 0.),
                    linear_color_stop(rgba(0x00000000), 1.),
                ),
            ))
            .child(
                div()
                    .id("controls")
                    .occlude()
                    .relative()
                    .px(px(BAR_EDGE))
                    .pb(px(BAR_BOTTOM))
                    .flex()
                    .flex_col()
                    .gap(px(BAR_GAP))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.hovering_controls = *hovered;
                        cx.notify();
                    }))
                    .child(top_row)
                    .child(div().flex().child(self.seek_bar(state, DockStyle::Bar, cx)))
                    .child(times),
            )
    }
}

/// The floating dock's volume control: a mute button and an always-visible slider.
pub(super) fn floating_volume(
    view: &PlayerView,
    state: &PlayerState,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(icon_button("mute", PlayerView::volume_icon(state), 18.).on_click(cx.listener(
            |this, _, window, cx| {
                this.toggle_mute(&super::ToggleMute, window, cx);
            },
        )))
        .child(view.volume_slider(state, 84., cx))
}
