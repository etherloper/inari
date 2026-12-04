//! Rendering for the player window.

use gpui::{
    Animation, AnimationExt as _, ClickEvent, Context, CursorStyle, DispatchPhase, Div, ElementId,
    ExternalPaths, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Render, ScrollDelta, ScrollWheelEvent,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, canvas, div,
    ease_out_quint, img, prelude::FluentBuilder, px, relative, svg,
};

use super::{Drag, Panel, PlayerView, theme};
use crate::assets::Icon;
use crate::player::{DEFAULT_SUB_MARGIN, PlayerState, format_time, sub_margin_for_overlay};
use crate::settings::ScrollAction;

pub(super) const CONTROLS_MAX_WIDTH: f32 = 760.0;
pub(super) const PLAYLIST_WIDTH: f32 = 320.0;
/// Bottom margin plus control-bar height plus a little breathing room.
const CONTROLS_COVERED_HEIGHT: f32 = 16.0 + 92.0 + 8.0;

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
        let target = self.player.as_ref().map(|p| p.video().target_size());
        let has_video = state.is_some_and(PlayerState::has_video);
        let audio_only = state.is_some_and(|s| !s.idle && !s.has_video());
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
            let name = path
                .file_name()
                .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
            let target = path.clone();
            div()
                .id(ElementId::named_usize("recent", i))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .child(icon(Icon::Film, 16.))
                .child(div().flex().flex_col().min_w_0().child(div().truncate().child(name)).child(
                    div().truncate().text_xs().text_color(theme::text_muted()).child(folder),
                ))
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
                                    .child("Drop a video here, or open one to start watching."),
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

    fn seek_bar(&self, state: &PlayerState, cx: &mut Context<Self>) -> impl IntoElement {
        let progress = self.seek_preview.unwrap_or_else(|| state.progress());
        let bounds = self.seek_bounds.clone();
        let duration = state.duration.unwrap_or(0.0);
        let seekable = duration > 0.0;
        div()
            .id("seek")
            .relative()
            .flex_1()
            .h(px(20.))
            .flex()
            .items_center()
            .when(seekable, |el| el.cursor_pointer())
            .child(canvas(move |b, _, _| bounds.set(b), |_, (), _, _| {}).absolute().size_full())
            .child(
                div().relative().w_full().h(px(4.)).rounded_full().bg(theme::track()).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(relative(progress))
                        .rounded_full()
                        .bg(theme::active()),
                ),
            )
            .when(seekable, |el| {
                el.child(
                    div()
                        .absolute()
                        .left(relative(progress))
                        .ml(px(-6.))
                        .size(px(12.))
                        .rounded_full()
                        .bg(gpui::white())
                        .shadow_sm(),
                )
            })
            .when_some(self.seek_hover.filter(|_| seekable), |el, fraction| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(24.))
                        .left(relative(fraction))
                        .ml(px(-32.))
                        .w(px(64.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded(px(6.))
                                .bg(theme::panel())
                                .text_xs()
                                .child(format_time(f64::from(fraction) * duration)),
                        ),
                )
            })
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

    fn volume_control(&self, state: &PlayerState, cx: &mut Context<Self>) -> impl IntoElement {
        let level = if state.muted { 0.0 } else { (state.volume / 100.0).clamp(0.0, 1.0) as f32 };
        let glyph = if state.muted || state.volume <= 0.0 {
            Icon::VolumeMute
        } else if state.volume < 50.0 {
            Icon::VolumeLow
        } else {
            Icon::Volume
        };
        let bounds = self.volume_bounds.clone();
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(icon_button("mute", glyph, 18.).on_click(cx.listener(|this, _, window, cx| {
                this.toggle_mute(&super::ToggleMute, window, cx);
            })))
            .child(
                div()
                    .id("volume")
                    .relative()
                    .w(px(84.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(
                        canvas(move |b, _, _| bounds.set(b), |_, (), _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(theme::track())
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.start_drag(Drag::Volume, e.position, cx);
                        }),
                    ),
            )
    }

    fn controls(&self, state: &PlayerState, window: &Window, cx: &mut Context<Self>) -> Div {
        let fullscreen = window.is_fullscreen();
        let has_playlist = state.playlist.len() > 1;
        let position = state.position.unwrap_or(0.0);
        let duration = state.duration.unwrap_or(0.0);
        let shown_position = self.seek_preview.map_or(position, |f| f64::from(f) * duration);
        let right_label = if self.show_remaining && duration > 0.0 {
            format!("−{}", format_time(duration - shown_position))
        } else {
            format_time(duration)
        };
        let transport = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                icon_button("prev", Icon::SkipPrev, 18.)
                    .when(!has_playlist, |el| el.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_action_prev(window, cx);
                    })),
            )
            .child(
                icon_button("play", if state.paused { Icon::Play } else { Icon::Pause }, 26.)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_pause(&super::TogglePause, window, cx)
                    })),
            )
            .child(
                icon_button("next", Icon::SkipNext, 18.)
                    .when(!has_playlist, |el| el.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_action_next(window, cx);
                    })),
            );

        let extras = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                icon_button("tracks", Icon::Tracks, 18.)
                    .when(self.panel == Panel::Tracks, |el| el.bg(theme::pressed()))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Tracks, cx))),
            )
            .child(
                icon_button("playlist", Icon::Playlist, 18.)
                    .when(self.panel == Panel::Playlist, |el| el.bg(theme::pressed()))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Playlist, cx))),
            )
            .child(
                icon_button(
                    "fullscreen",
                    if fullscreen { Icon::FullscreenExit } else { Icon::Fullscreen },
                    18.,
                )
                .on_click(|_, window, _| window.toggle_fullscreen()),
            );

        div()
            .absolute()
            .bottom(px(16.))
            // The dock stays put when a side pane opens; the pane slides over it.
            .left_0()
            .right_0()
            .px(px(16.))
            .flex()
            .justify_center()
            .child(
                div()
                    .id("controls")
                    .occlude()
                    .w_full()
                    .max_w(px(CONTROLS_MAX_WIDTH))
                    .px_3()
                    .pt_2()
                    .pb_3()
                    .rounded(px(14.))
                    .bg(theme::panel())
                    .border_1()
                    .border_color(theme::panel_border())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.hovering_controls = *hovered;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().flex_1().flex().child(self.volume_control(state, cx)))
                            .child(transport)
                            .child(div().flex_1().flex().justify_end().child(extras)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_1()
                            .text_xs()
                            .child(div().min_w(px(44.)).child(format_time(shown_position)))
                            .child(self.seek_bar(state, cx))
                            .child(
                                div()
                                    .id("duration")
                                    .min_w(px(44.))
                                    .flex()
                                    .justify_end()
                                    .cursor_pointer()
                                    .child(right_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_remaining = !this.show_remaining;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    fn on_action_next(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.playlist_next();
            None
        });
    }

    fn on_action_prev(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.playlist_prev();
            None
        });
    }

    /// While a slider is being dragged, follow the mouse anywhere in the
    /// window (not just over the slider) until the button is released.
    fn drag_tracker(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.drag?;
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
                            let _ = on_up.update(cx, |this, cx| this.end_drag(cx));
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
        self.controls_generation += 1;
        self.controls_faded_out = false;
        self.controls_fade_task = (!shown).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(super::CONTROLS_FADE_OUT).await;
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
            }
        }
        let shown = self.controls_shown();
        let state = self.player.as_ref().map(|p| p.state.clone());
        let idle = state.as_ref().is_none_or(|s| s.idle && s.playlist.is_empty());
        self.track_controls_fade(shown, cx);
        let fading_out = !shown && !self.controls_faded_out;

        // Lift subtitles above the controls while they're showing.
        let viewport = window.viewport_size();
        if let Some(player) = self.player.as_mut() {
            let margin = match player.state.video_size {
                Some((w, h)) if shown && !idle => sub_margin_for_overlay(
                    (viewport.width / px(1.), viewport.height / px(1.)),
                    w as f32 / h as f32,
                    CONTROLS_COVERED_HEIGHT,
                ),
                _ => DEFAULT_SUB_MARGIN,
            };
            player.set_sub_margin(margin);
        }

        let root = div()
            .id("player")
            .key_context(super::CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(theme::backdrop())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .text_sm()
            .when(!shown, |el| el.cursor(CursorStyle::None))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                this.pointer_inside = true;
                this.show_controls(cx);
            }))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if e.click_count() == 2 && !this.state().is_none_or(|s| s.idle) {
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

        let root = Self::register_actions(root, cx);

        if let Some(error) = self.startup_error.clone() {
            return root.child(self.startup_error_view(error));
        }
        let Some(state) = state else { return root };

        root.child(self.video_layer(Some(&state)))
            .when(idle, |el| el.child(self.welcome(cx)))
            .children(self.render_osd())
            .when((shown || fading_out) && !idle, |el| {
                let generation = self.controls_generation;
                let (duration, from, to) = if shown {
                    (super::CONTROLS_FADE_IN, 0.0, 1.0)
                } else {
                    (super::CONTROLS_FADE_OUT, 1.0, 0.0)
                };
                el.child(self.controls(&state, window, cx).with_animation(
                    ElementId::NamedInteger("controls-fade".into(), generation),
                    Animation::new(duration).with_easing(ease_out_quint()),
                    move |el, delta| el.opacity(from + (to - from) * delta),
                ))
            })
            .when(self.panel == Panel::Tracks && !idle, |el| {
                el.child(self.settings_panel(&state, window, cx))
            })
            .when(self.panel == Panel::Playlist, |el| el.child(self.playlist_panel(&state, cx)))
            .when(self.panel == Panel::Preferences, |el| el.child(self.preferences_pane(cx)))
            .children(self.drag_tracker(cx))
    }
}
