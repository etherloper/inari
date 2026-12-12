//! Rendering for the player window.

use gpui::{
    Animation, AnimationExt as _, ClickEvent, Context, CursorStyle, DispatchPhase, Div, ElementId,
    ExternalPaths, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Render, ScrollDelta, ScrollWheelEvent,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, canvas, div,
    ease_in_out, img, prelude::FluentBuilder, px, svg,
};

use super::{Panel, PlayerView, theme};
use crate::assets::Icon;
use crate::player::{DEFAULT_SUB_MARGIN, PlayerState, TrackKind, is_url, sub_margin_for_overlay};
use crate::settings::ScrollAction;

pub(super) const PLAYLIST_WIDTH: f32 = 320.0;

/// A recent entry's icon, name and second line: a file's folder, or a
/// link's host.
fn recent_label(path: &std::path::Path) -> (Icon, String, String) {
    let text = path.to_string_lossy();
    if let Some(account) = crate::xtream::Account::from_url(&text) {
        let who = format!("Xtream account · {}", account.username);
        return (Icon::Tv, account.host().to_owned(), who);
    }
    if is_url(&text) {
        let (_, rest) = text.split_once("://").unwrap_or_default();
        let (host, tail) = rest.split_once('/').unwrap_or((rest, ""));
        let tail = tail.split(['?', '#']).next().unwrap_or_default();
        let name = tail.rsplit('/').find(|s| !s.is_empty()).unwrap_or(host);
        return (Icon::Link, name.to_owned(), host.to_owned());
    }
    let name = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
    (Icon::Film, name, folder)
}

/// A quiet line in the middle of the window while something loads.
fn loading_note(text: &'static str) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::text_muted())
        .child(text)
}

pub(super) fn icon(icon: Icon, size: f32) -> impl IntoElement {
    svg().path(icon.path()).size(px(size)).flex_none().text_color(theme::text())
}

pub(super) fn icon_button(id: impl Into<ElementId>, glyph: Icon, size: f32) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size + 14.0))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .active(|s| s.bg(theme::pressed()))
        .child(icon(glyph, size))
}

fn section_label(label: &'static str) -> impl IntoElement {
    div()
        .px_2()
        .pt_2()
        .pb_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_muted())
        .child(label)
}

impl PlayerView {
    fn video_layer(&self, state: Option<&PlayerState>) -> impl IntoElement {
        let target = self.player.as_ref().and_then(|p| p.video()).map(|v| v.target_size());
        let has_video = state.is_some_and(PlayerState::has_video);
        // Only once the tracks are known: a video's size arrives a moment
        // after it starts loading, and it isn't music in the meantime.
        let audio_only = !self.opening
            && state.is_some_and(|s| {
                !s.idle
                    && !s.has_video()
                    && !s.tracks.is_empty()
                    && s.tracks_of(TrackKind::Video).next().is_none()
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                // Measures the video area so frames are rendered at screen size.
                canvas(
                    move |bounds, window, _| {
                        if let Some(target) = target {
                            let scale = window.scale_factor();
                            let w = (bounds.size.width / px(1.) * scale).round() as u32;
                            let h = (bounds.size.height / px(1.) * scale).round() as u32;
                            target.set(w, h);
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .when_some(self.frame.clone().filter(|_| has_video), |el, frame| {
                el.child(img(frame).size_full().object_fit(ObjectFit::Contain))
            })
            .when(audio_only, |el| {
                let title = state.and_then(|s| s.media_title.clone()).unwrap_or_default();
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .size(px(120.))
                                .rounded(px(24.))
                                .bg(theme::hover())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Music, 56.)),
                        )
                        .child(div().text_xl().font_weight(FontWeight::MEDIUM).child(title)),
                )
            })
    }

    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let recent = self.recent.iter().take(6).enumerate().map(|(i, path)| {
            let (glyph, name, folder) = recent_label(path);
            let target = path.clone();
            let forget = path.to_string_lossy().into_owned();
            div()
                .id(ElementId::named_usize("recent", i))
                .group("recent")
                .flex()
                .items_center()
                .gap_3()
                .pl_3()
                .pr_1()
                .py_2()
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .child(icon(glyph, 16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(name))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(folder),
                        ),
                )
                // Shown on hover: take it off the list (an account is signed
                // out of, and its downloads deleted).
                .child(
                    div().invisible().group_hover("recent", |s| s.visible()).child(
                        icon_button(ElementId::named_usize("recent-forget", i), Icon::Close, 12.)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.forget_source(&forget, &[]);
                                cx.notify();
                            })),
                    ),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_paths(vec![target.clone()], false, cx);
                }))
        });
        let has_recent = !self.recent.is_empty();

        div()
            .absolute()
            .inset_0()
            // Stay centred in the space the Settings pane leaves.
            .right(px(self.right_inset()))
            .bg(theme::welcome_backdrop())
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(420.))
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .child(
                                div().text_3xl().font_weight(FontWeight::SEMIBOLD).child("Inari"),
                            )
                            .child(
                                div()
                                    .text_color(theme::text_muted())
                                    .child("Drop a video here, or open a file or a link."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("open")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_4()
                                    .py_2()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .bg(theme::active())
                                    .hover(|s| s.opacity(0.9))
                                    .child("Open File…")
                                    .text_color(theme::on_active())
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(div().text_xs().opacity(0.8).child(
                                        if cfg!(target_os = "macos") { "⌘O" } else { "Ctrl+O" },
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.prompt_open(false, window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("open-url")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_4()
                                    .py_2()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .bg(theme::hover())
                                    .hover(|s| s.bg(theme::pressed()))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(icon(Icon::Link, 16.))
                                    .child("Open URL…")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_url_dialog(window, cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id("welcome-settings")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_4()
                                    .py_2()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .bg(theme::hover())
                                    .hover(|s| s.bg(theme::pressed()))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(icon(Icon::Settings, 16.))
                                    .child("Settings")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        // The player's own click handler closes panels.
                                        cx.stop_propagation();
                                        this.toggle_panel(Panel::Preferences, cx)
                                    })),
                            ),
                    )
                    .when(has_recent, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .pr_1()
                                        .child(section_label("RECENT"))
                                        .child(
                                            div()
                                                .id("clear-recent")
                                                .px_2()
                                                .py(px(2.))
                                                .rounded(px(6.))
                                                .cursor_pointer()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .hover(|s| {
                                                    s.bg(theme::hover()).text_color(theme::text())
                                                })
                                                .child("Clear")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    crate::storage::clear_recent(&mut this.recent);
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .children(recent),
                        )
                    }),
            )
    }

    fn startup_error_view(&self, error: SharedString) -> impl IntoElement {
        div().absolute().inset_0().flex().items_center().justify_center().p_8().child(
            div()
                .max_w(px(520.))
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Inari couldn't start mpv"),
                )
                .child(div().text_color(theme::text_muted()).child(error))
                .child(div().text_color(theme::text_muted()).child(
                    "Inari plays video through libmpv. Put libmpv-2.dll (Windows), libmpv.dylib \
                     (macOS) or libmpv.so.2 (Linux) next to the Inari executable or install mpv \
                     with your package manager, then reopen Inari.",
                )),
        )
    }

    /// While a slider is being dragged, follow the mouse anywhere in the
    /// window (not just over the slider) until the button is released.
    fn drag_tracker(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.drag.is_none() && !self.holding() {
            return None;
        }
        let entity = cx.entity().downgrade();
        Some(
            canvas(
                |_, _, _| {},
                move |_, (), window, _| {
                    let on_move = entity.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = on_move.update(cx, |this, cx| this.drag_to(e.position, cx));
                        }
                    });
                    let on_up = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = on_up.update(cx, |this, cx| {
                                // Wherever the button comes up, even over the controls.
                                if this.drag.is_some() {
                                    this.end_drag(cx);
                                }
                                this.end_hold(cx);
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_0(),
        )
    }

    /// Starts a fade whenever the dock's visibility flips, and drops it from
    /// the tree once a fade-out has played.
    fn track_controls_fade(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown == self.controls_was_shown {
            return;
        }
        self.controls_was_shown = shown;
        // Leaving the window hides them quickly; otherwise they fade gently.
        self.controls_fade = if !shown && !self.pointer_inside {
            super::CONTROLS_LEAVE_FADE
        } else {
            super::CONTROLS_FADE
        };
        self.controls_generation += 1;
        self.controls_faded_out = false;
        let fade = self.controls_fade;
        self.controls_fade_task = (!shown).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(fade).await;
                let _ = this.update(cx, |this, cx| {
                    this.controls_faded_out = true;
                    cx.notify();
                });
            })
        });
    }

    fn on_scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        // One wheel notch, or STEP pixels of trackpad scrolling, is 5% volume
        // or one seek step, depending on the settings.
        // Wheels report lines (3 per notch on Windows by default), so count
        // each line event as one notch instead of converting it to pixels.
        const STEP: f32 = 24.0;
        const VOLUME_PER_STEP: f64 = 5.0;
        const LINES_PER_NOTCH: f32 = 3.0;
        let action = cx.global::<crate::settings::Settings>().scroll_action;
        if action == ScrollAction::Nothing || self.state().is_none_or(|s| s.idle) {
            return;
        }
        self.scroll_accumulator += match event.delta {
            ScrollDelta::Lines(lines) if lines.y != 0.0 => {
                // Fast flicks can arrive as one event covering several notches.
                let notches = (lines.y.abs() / LINES_PER_NOTCH).round().max(1.0);
                STEP * notches.copysign(lines.y)
            }
            ScrollDelta::Lines(_) => 0.0,
            ScrollDelta::Pixels(pixels) => pixels.y / px(1.),
        };
        let steps = (self.scroll_accumulator / STEP).trunc();
        if steps != 0.0 {
            self.scroll_accumulator -= steps * STEP;
            match action {
                ScrollAction::Volume => self.change_volume(f64::from(steps) * VOLUME_PER_STEP, cx),
                // Scrolling up moves forward, like turning the volume up.
                ScrollAction::Seek => self.seek_step(f64::from(steps), cx),
                ScrollAction::Nothing => {}
            }
        }
    }
}

/// What sits behind the UI where the video goes.
enum VideoCover {
    /// A solid backdrop: no video yet, or video drawn by the UI itself.
    Opaque,
    /// The backdrop fading away as mpv's own output appears.
    Fading(f32),
    /// Nothing: mpv's video window shows through.
    None,
}

impl PlayerView {
    fn video_cover(&self, window: &mut Window) -> VideoCover {
        #[cfg(windows)]
        let embedded = self.video_host.is_some();
        #[cfg(not(windows))]
        let embedded = false;
        let Some(elapsed) = self.video_ready_at.filter(|_| embedded).map(|at| at.elapsed()) else {
            return VideoCover::Opaque;
        };
        let (hold, fade) = (super::COVER_HOLD, super::COVER_FADE);
        if elapsed >= hold + fade {
            return VideoCover::None;
        }
        window.request_animation_frame();
        let faded = elapsed.saturating_sub(hold).as_secs_f32() / fade.as_secs_f32();
        VideoCover::Fading(1.0 - faded)
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }

        // GPUI re-renders when the pointer enters or leaves the window.
        let inside = window.is_window_hovered();
        if inside != self.pointer_inside {
            self.pointer_inside = inside;
            if !inside {
                self.hovering_controls = false;
                self.hovering_volume = false;
            }
        }
        self.track_volume_reveal();
        let shown = self.controls_shown();
        let state = self.player.as_ref().map(|p| p.state.clone());
        let idle = state.as_ref().is_none_or(|s| s.idle && s.playlist.is_empty());
        self.track_empty_size(idle && !self.opening, window);
        self.track_controls_fade(shown, cx);
        let fading_out = !shown && !self.controls_faded_out;

        // Lift subtitles above the controls while they're showing.
        let viewport = window.viewport_size();
        #[cfg(windows)]
        if let Some(host) = self.video_host.as_mut() {
            let scale = window.scale_factor();
            host.resize(
                (viewport.width / px(1.) * scale).round() as i32,
                (viewport.height / px(1.) * scale).round() as i32,
            );
        }
        if let Some(player) = self.player.as_mut() {
            let margin = match player.state.video_size {
                Some((w, h)) if shown && !idle => sub_margin_for_overlay(
                    (viewport.width / px(1.), viewport.height / px(1.)),
                    w as f32 / h as f32,
                    super::dock::DOCK_HEIGHT + 8.0,
                ),
                _ => DEFAULT_SUB_MARGIN,
            };
            player.set_sub_margin(margin);
        }

        let typing =
            self.open_dialog.is_some() || self.guide_open() || self.tv_search_focused(window, cx);
        let root = div()
            .id("player")
            // While the Open URL dialog or the channel search has the
            // keyboard, typing goes to its field.
            .key_context(if typing { super::DIALOG_CONTEXT_ROOT } else { super::CONTEXT })
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            // With mpv drawing into its own window underneath, the root
            // stays clear and a cover hides that window until it has video.
            .map(|el| match self.video_cover(window) {
                VideoCover::Opaque => el.bg(theme::backdrop()),
                VideoCover::None => el,
                VideoCover::Fading(opacity) => {
                    el.child(div().absolute().inset_0().bg(theme::backdrop()).opacity(opacity))
                }
            })
            .text_color(theme::text())
            .font_family(theme::FONT)
            .text_sm()
            .when(!shown, |el| el.cursor(CursorStyle::None))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                this.pointer_inside = true;
                this.show_controls(cx);
            }))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            // Holding the button at either edge of the picture rewinds or
            // fast-forwards.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.start_hold(e.position.x, window, cx);
                }),
            )
            // Right-clicking the picture plays or pauses.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    if !this.state().is_none_or(|s| s.idle) {
                        this.toggle_pause(&super::TogglePause, window, cx);
                    }
                }),
            )
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if e.click_count() == 2
                    && !this.hold_just_ended()
                    && !this.state().is_none_or(|s| s.idle)
                {
                    window.toggle_fullscreen();
                } else if this.panel != Panel::None {
                    this.panel = Panel::None;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.open_paths(paths.paths().to_vec(), false, cx);
            }))
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style.border_2().border_color(theme::active())
            });

        // The window buttons come and go with the controls, and stay while
        // nothing is playing or a menu is open.
        let sidebar = matches!(self.panel, Panel::Playlist | Panel::Preferences);
        let controls_up = (shown || fading_out) && !idle && !self.opening;
        let title_bar = {
            let pinned = idle || self.panel != Panel::None;
            let fade = if pinned {
                None
            } else if shown {
                Some((0.0, 1.0, self.controls_fade))
            } else {
                Some((1.0, 0.0, self.controls_fade))
            };
            self.title_bar(window, pinned || shown || fading_out, fade, !idle && !sidebar, cx)
        };

        let root = Self::register_actions(root, cx);

        if let Some(error) = self.startup_error.clone() {
            return root.child(self.startup_error_view(error)).children(title_bar);
        }
        let Some(state) = state else { return root.children(title_bar) };

        root.child(self.video_layer(Some(&state)))
            .when(idle && !self.opening && self.failure.is_none(), |el| el.child(self.welcome(cx)))
            .children(self.failure_card(cx))
            .when(self.loading_playlist(), |el| el.child(loading_note("Loading channels…")))
            .when(controls_up, |el| {
                let generation = self.controls_generation;
                let (from, to) = if shown { (0.0, 1.0) } else { (1.0, 0.0) };
                el.child(self.controls_overlay(&state, window, cx).with_animation(
                    ElementId::NamedInteger("controls-fade".into(), generation),
                    Animation::new(self.controls_fade).with_easing(ease_in_out),
                    move |el, delta| el.opacity(from + (to - from) * delta),
                ))
            })
            .children(self.render_osd())
            .children(self.render_play_flash())
            .children(self.render_hold_osd())
            .when(self.panel == Panel::Tracks && !idle, |el| {
                el.child(self.settings_panel(&state, window, cx))
            })
            .when(self.panel == Panel::Playlist, |el| {
                if self.tv.is_some() {
                    el.child(self.channels_panel(window, cx))
                } else {
                    el.child(self.playlist_panel(&state, window, cx).into_any_element())
                }
            })
            .when(self.panel == Panel::Preferences, |el| {
                el.child(self.preferences_pane(window, cx))
            })
            .children(self.drag_tracker(cx))
            .children(self.guide_overlay(window, cx))
            .children(self.url_dialog(cx))
            .children(title_bar)
    }
}
