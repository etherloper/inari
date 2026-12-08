//! The settings menu (YouTube-style: a list of settings that open sub-pages)
//! and the playlist sidebar.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClickEvent, Context, ElementId, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, Window, canvas, div, ease_out_quint,
    prelude::FluentBuilder, px, relative, rgba,
};

use super::view::{PLAYLIST_WIDTH, icon, icon_button};
use super::{Drag, Panel, PlayerView, SettingsPage, format_delay, format_speed, theme};
use crate::assets::Icon;
use crate::player::{
    PlayerState, SPEED_SLIDER_MAX, SPEED_SLIDER_MIN, SPEED_STEPS, Track, TrackKind, chapter_index,
    format_time,
};

const SETTINGS_WIDTH: f32 = 300.0;
const MENU_ROW_HEIGHT: f32 = 38.0;
const MENU_RISE: Duration = Duration::from_millis(200);
const MENU_PAGE_SLIDE: Duration = Duration::from_millis(240);
/// Track lists scroll past this height: five and a half 40px rows, so the cut-off
/// row hints that there's more below.
const TRACK_LIST_MAX_HEIGHT: f32 = 220.0;

pub(super) type Listener = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A list of choices that scrolls once it's taller than [`TRACK_LIST_MAX_HEIGHT`].
/// The stable id keeps the scroll position while the panel re-renders.
fn scroll_list(id: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
    div()
        .id(id)
        .max_h(px(TRACK_LIST_MAX_HEIGHT))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .children(rows)
}

/// A thin rule between groups of rows.
fn divider() -> impl IntoElement {
    div().my_1().mx_2().h(px(1.)).bg(theme::panel_border())
}

/// A label on the left and a control on the right.
fn setting_row(label: impl IntoElement, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .min_h(px(40.))
        .px_3()
        .child(div().text_sm().child(label))
        .child(control)
}

/// A setting label with its keyboard shortcut in a small key cap.
fn with_key(label: &'static str, key: &'static str) -> impl IntoElement {
    div().flex().items_center().gap_2().child(label).child(
        div()
            .px(px(5.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme::panel_border())
            .text_xs()
            .text_color(theme::text_muted())
            .child(key),
    )
}

/// `[−] value [+]`, plus a reset button while the value isn't the default.
pub(super) fn stepper(
    id: &'static str,
    value: String,
    minus: Listener,
    plus: Listener,
    reset: Option<Listener>,
) -> impl IntoElement {
    let child_id = |suffix: &'static str| {
        ElementId::NamedChild(Box::new(ElementId::Name(id.into())), suffix.into())
    };
    let button = |suffix: &'static str, glyph: Icon, on_click: Listener| {
        div()
            .id(child_id(suffix))
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::pressed()))
            .child(icon(glyph, 12.))
            .on_click(on_click)
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .children(reset.map(|on_click| {
            div()
                .id(child_id("reset"))
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .cursor_pointer()
                .opacity(0.7)
                .hover(|s| s.bg(theme::hover()).opacity(1.0))
                .child(icon(Icon::Reset, 13.))
                .on_click(on_click)
        }))
        .child(
            div()
                .flex()
                .items_center()
                .p(px(2.))
                .rounded(px(9.))
                .bg(theme::hover())
                .child(button("minus", Icon::Minus, minus))
                .child(
                    div()
                        .min_w(px(56.))
                        .flex()
                        .justify_center()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(value),
                )
                .child(button("plus", Icon::Plus, plus)),
        )
}

pub(super) fn switch(id: &'static str, on: bool, on_click: Listener) -> impl IntoElement {
    div()
        .id(id)
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .flex_none()
        .rounded_full()
        .cursor_pointer()
        .bg(if on { theme::active() } else { theme::track() })
        .flex()
        .when(on, |el| el.justify_end())
        .child(div().size(px(16.)).rounded_full().bg(if on {
            theme::on_active()
        } else {
            theme::active()
        }))
        .on_click(on_click)
}

/// A main-menu row: icon, label, then the current value and a chevron.
fn menu_row(
    id: &'static str,
    glyph: Icon,
    label: &'static str,
    value: String,
    on_click: Listener,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .h(px(MENU_ROW_HEIGHT))
        .px_3()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .child(icon(glyph, 18.))
        .child(div().flex_none().text_sm().child(label))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .text_sm()
                .text_color(theme::text_muted())
                .child(div().truncate().child(value)),
        )
        .child(icon(Icon::ChevronRight, 16.))
        .on_click(on_click)
}

/// A main-menu row with a switch instead of a sub-page.
fn toggle_row(
    id: &'static str,
    glyph: Icon,
    label: &'static str,
    key: &'static str,
    on: bool,
    on_click: Listener,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_3()
        .h(px(MENU_ROW_HEIGHT))
        .px_3()
        .child(icon(glyph, 18.))
        .child(div().flex_1().text_sm().child(with_key(label, key)))
        .child(switch(id, on, on_click))
}

/// A choice on a sub-page, on one line: a check mark when selected, the name,
/// and its format details (e.g. "SRT", "AAC · 5.1 · 48 kHz") on the right.
fn option_row(
    id: ElementId,
    name: String,
    details: String,
    selected: bool,
    on_click: Listener,
) -> impl IntoElement {
    div()
        .id(id)
        // Keep the full height inside the scrolling list, which would
        // otherwise squash rows to fit its max height.
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .h(px(MENU_ROW_HEIGHT))
        .px_3()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::hover()))
        .child(
            div().size(px(18.)).flex_none().when(selected, |el| el.child(icon(Icon::Check, 18.))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .when(selected, |el| el.font_weight(FontWeight::MEDIUM))
                .truncate()
                .child(name),
        )
        .when(!details.is_empty(), |el| {
            el.child(
                div()
                    .flex_none()
                    .max_w(px(150.))
                    .text_xs()
                    .text_color(theme::text_muted())
                    .truncate()
                    .child(details),
            )
        })
        .on_click(on_click)
}

/// "English", "Track 2" or `none` when nothing of that kind is selected.
fn selected_label(state: &PlayerState, kind: TrackKind, none: &str) -> String {
    state.tracks_of(kind).find(|t| t.selected).map_or_else(|| none.to_owned(), Track::label)
}

fn speed_label(speed: f64) -> String {
    if (speed - 1.0).abs() < 1e-6 {
        "Normal".to_owned()
    } else {
        format!("{}×", format_speed(speed))
    }
}

impl PlayerView {
    /// Horizontal space the welcome screen avoids on the right.
    pub(super) fn right_inset(&self) -> f32 {
        if self.panel == Panel::Preferences { super::prefs::PANE_WIDTH } else { 0.0 }
    }

    fn listener(
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Listener {
        Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| f(this, window, cx)))
    }

    fn go_to(page: SettingsPage, cx: &mut Context<Self>) -> Listener {
        Self::listener(cx, move |this, _, cx| {
            this.settings_page = page;
            cx.notify();
        })
    }

    /// Sub-page header: a back arrow and title, with an optional action on the right.
    fn page_header(
        &self,
        title: &'static str,
        back: SettingsPage,
        action: Option<(&'static str, SettingsPage)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .mb_1()
            .pb_1()
            .border_b_1()
            .border_color(theme::panel_border())
            .child(
                div()
                    .id("settings-back")
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(MENU_ROW_HEIGHT))
                    .pl(px(6.))
                    .pr_3()
                    .cursor_pointer()
                    .opacity(0.9)
                    .hover(|s| s.opacity(1.0))
                    .child(icon(Icon::ChevronLeft, 18.))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                    .on_click(Self::go_to(back, cx)),
            )
            .children(action.map(|(label, page)| {
                div()
                    .id("settings-action")
                    .px_3()
                    .py(px(6.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
                    .child(label)
                    .on_click(Self::go_to(page, cx))
            }))
    }

    fn track_options(
        &self,
        state: &PlayerState,
        kind: TrackKind,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let prefix = if kind == TrackKind::Audio { "audio-track" } else { "sub-track" };
        state
            .tracks_of(kind)
            .map(|track| {
                let id = track.id;
                option_row(
                    ElementId::NamedInteger(prefix.into(), id as u64),
                    track.label(),
                    track.details(),
                    track.selected,
                    Self::listener(cx, move |this, _, cx| {
                        if let Some(p) = this.player.as_ref() {
                            p.select_track(kind, Some(id));
                        }
                        cx.notify();
                    }),
                )
                .into_any_element()
            })
            .collect()
    }

    fn empty_note(text: &'static str) -> impl IntoElement {
        div().px_3().py_2().text_sm().text_color(theme::text_muted()).child(text)
    }

    fn main_page(&self, state: &PlayerState, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(menu_row(
                "menu-audio",
                Icon::Headphones,
                "Audio track",
                selected_label(state, TrackKind::Audio, "None"),
                Self::go_to(SettingsPage::Audio, cx),
            ))
            .child(menu_row(
                "menu-subtitles",
                Icon::Subtitles,
                "Subtitles",
                if state.sub_visible {
                    selected_label(state, TrackKind::Subtitle, "Off")
                } else {
                    "Hidden".to_owned()
                },
                Self::go_to(SettingsPage::Subtitles, cx),
            ))
            .child(menu_row(
                "menu-speed",
                Icon::Speed,
                "Playback speed",
                speed_label(state.speed),
                Self::go_to(SettingsPage::Speed, cx),
            ))
            .when(!state.chapters.is_empty(), |el| {
                let position = state.position.unwrap_or(0.0);
                let current = state.chapter_at(position).and_then(|c| c.title.clone());
                el.child(menu_row(
                    "menu-chapters",
                    Icon::Chapters,
                    "Chapters",
                    current.unwrap_or_default(),
                    Self::go_to(SettingsPage::Chapters, cx),
                ))
            })
            .child(divider())
            .child(toggle_row(
                "loop",
                Icon::Repeat,
                "Loop",
                "L",
                state.looping,
                Self::listener(cx, |this, _, cx| this.toggle_loop(cx)),
            ))
            .child(toggle_row(
                "flip",
                Icon::Flip,
                "Flip horizontally",
                "H",
                state.flipped,
                Self::listener(cx, |this, _, cx| this.toggle_flip(cx)),
            ))
            .child(divider())
            .child(menu_row(
                "menu-all-settings",
                Icon::Settings,
                "All settings",
                if cfg!(target_os = "macos") { "⌘," } else { "Ctrl+," }.to_owned(),
                Self::listener(cx, |this, _, cx| this.toggle_panel(Panel::Preferences, cx)),
            ))
            .into_any_element()
    }

    fn audio_page(&self, state: &PlayerState, cx: &mut Context<Self>) -> AnyElement {
        let tracks = self.track_options(state, TrackKind::Audio, cx);
        let delay = state.audio_delay;
        div()
            .flex()
            .flex_col()
            .child(self.page_header("Audio track", SettingsPage::Main, None, cx))
            .when(tracks.is_empty(), |el| el.child(Self::empty_note("No audio tracks")))
            .child(scroll_list("audio-tracks", tracks))
            .child(divider())
            .child(setting_row(
                "Audio delay",
                stepper(
                    "audio-delay",
                    format_delay(delay),
                    Self::listener(cx, |this, _, cx| this.audio_delay(-0.05, cx)),
                    Self::listener(cx, |this, _, cx| this.audio_delay(0.05, cx)),
                    (delay != 0.0).then(|| {
                        Self::listener(cx, |this, _, cx| {
                            if let Some(p) = this.player.as_mut() {
                                p.set_audio_delay(0.0);
                            }
                            cx.notify();
                        })
                    }),
                ),
            ))
            .into_any_element()
    }

    fn subtitles_page(&self, state: &PlayerState, cx: &mut Context<Self>) -> AnyElement {
        let none_selected = !state.tracks_of(TrackKind::Subtitle).any(|t| t.selected);
        let off = option_row(
            "sub-off".into(),
            "Off".to_owned(),
            String::new(),
            none_selected,
            Self::listener(cx, |this, _, cx| {
                if let Some(p) = this.player.as_ref() {
                    p.select_track(TrackKind::Subtitle, None);
                }
                cx.notify();
            }),
        )
        .into_any_element();
        let mut rows = vec![off];
        rows.extend(self.track_options(state, TrackKind::Subtitle, cx));
        div()
            .flex()
            .flex_col()
            .child(self.page_header(
                "Subtitles",
                SettingsPage::Main,
                Some(("Options", SettingsPage::SubtitleOptions)),
                cx,
            ))
            .child(scroll_list("sub-tracks", rows))
            .child(divider())
            .child(
                div()
                    .id("load-sub")
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(MENU_ROW_HEIGHT))
                    .px_3()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .text_sm()
                    .hover(|s| s.bg(theme::hover()))
                    .child(icon(Icon::Plus, 18.))
                    .child("Load subtitle file…")
                    .on_click(cx.listener(|this, _, window, cx| this.prompt_subtitle(window, cx))),
            )
            .into_any_element()
    }

    fn subtitle_options_page(&self, state: &PlayerState, cx: &mut Context<Self>) -> AnyElement {
        let delay = state.sub_delay;
        let scale = state.sub_scale;
        div()
            .flex()
            .flex_col()
            .child(self.page_header("Subtitle options", SettingsPage::Subtitles, None, cx))
            .child(setting_row(
                with_key("Show subtitles", "V"),
                switch(
                    "sub-visible",
                    state.sub_visible,
                    Self::listener(cx, |this, _, cx| {
                        if let Some(p) = this.player.as_mut() {
                            p.toggle_sub_visibility();
                        }
                        cx.notify();
                    }),
                ),
            ))
            .child(setting_row(
                "Size",
                stepper(
                    "sub-scale",
                    format!("{:.0}%", scale * 100.0),
                    Self::listener(cx, |this, _, cx| {
                        if let Some(p) = this.player.as_mut() {
                            p.set_sub_scale(p.state.sub_scale - 0.05);
                        }
                        cx.notify();
                    }),
                    Self::listener(cx, |this, _, cx| {
                        if let Some(p) = this.player.as_mut() {
                            p.set_sub_scale(p.state.sub_scale + 0.05);
                        }
                        cx.notify();
                    }),
                    ((scale - 1.0).abs() > 1e-6).then(|| {
                        Self::listener(cx, |this, _, cx| {
                            if let Some(p) = this.player.as_mut() {
                                p.set_sub_scale(1.0);
                            }
                            cx.notify();
                        })
                    }),
                ),
            ))
            .child(setting_row(
                "Delay",
                stepper(
                    "sub-delay",
                    format_delay(delay),
                    Self::listener(cx, |this, _, cx| this.sub_delay(-0.1, cx)),
                    Self::listener(cx, |this, _, cx| this.sub_delay(0.1, cx)),
                    (delay != 0.0).then(|| {
                        Self::listener(cx, |this, _, cx| {
                            if let Some(p) = this.player.as_mut() {
                                p.set_sub_delay(0.0);
                            }
                            cx.notify();
                        })
                    }),
                ),
            ))
            .into_any_element()
    }

    /// The chapters with their start times. Picking one jumps to it and
    /// closes the menu.
    fn chapters_page(&self, state: &PlayerState, cx: &mut Context<Self>) -> AnyElement {
        let current = chapter_index(&state.chapters, state.position.unwrap_or(0.0));
        let rows = state
            .chapters
            .iter()
            .enumerate()
            .map(|(i, chapter)| {
                let time = chapter.time;
                option_row(
                    ElementId::named_usize("chapter", i),
                    chapter.title.clone().unwrap_or_else(|| format!("Chapter {}", i + 1)),
                    format_time(time),
                    current == Some(i),
                    Self::listener(cx, move |this, _, cx| {
                        this.with_player(cx, |p| {
                            p.seek_to(time);
                            None
                        });
                        this.panel = Panel::None;
                        cx.notify();
                    }),
                )
                .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .child(self.page_header("Chapters", SettingsPage::Main, None, cx))
            .child(scroll_list("chapters", rows))
            .into_any_element()
    }

    /// The speed in large type, a slider between round −/+ buttons, then presets.
    fn speed_page(&self, state: &PlayerState, cx: &mut Context<Self>) -> AnyElement {
        let speed = state.speed;
        let fraction = ((speed - SPEED_SLIDER_MIN) / (SPEED_SLIDER_MAX - SPEED_SLIDER_MIN))
            .clamp(0.0, 1.0) as f32;
        let bounds = self.panel_speed_bounds.clone();

        let round_button = |id: &'static str, glyph: Icon, listener: Listener| {
            div()
                .id(id)
                .size(px(30.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme::hover())
                .cursor_pointer()
                .hover(|s| s.bg(theme::pressed()))
                .child(icon(glyph, 14.))
                .on_click(listener)
        };

        let slider = div()
            .id("panel-speed")
            .relative()
            .flex_1()
            .h(px(24.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(canvas(move |b, _, _| bounds.set(b), |_, (), _, _| {}).absolute().size_full())
            .child(
                div().relative().w_full().h(px(4.)).rounded_full().bg(theme::track()).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(theme::active()),
                ),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(fraction))
                    .ml(px(-8.))
                    .size(px(16.))
                    .rounded_full()
                    .bg(theme::active())
                    .shadow_sm(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.start_drag(Drag::PanelSpeed, e.position, cx);
                }),
            );

        let chips: Vec<_> = SPEED_STEPS
            .iter()
            .copied()
            .filter(|s| *s <= SPEED_SLIDER_MAX)
            .enumerate()
            .map(|(i, preset)| {
                let active = (speed - preset).abs() < 1e-6;
                div()
                    .id(ElementId::named_usize("speed", i))
                    .flex_1()
                    .flex()
                    .justify_center()
                    .py(px(6.))
                    .rounded_full()
                    .text_xs()
                    .cursor_pointer()
                    .when(active, |el| {
                        el.bg(theme::active())
                            .text_color(theme::on_active())
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |el| el.bg(theme::hover()).hover(|s| s.bg(theme::pressed())))
                    .child(format_speed(preset))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_speed(preset, cx)))
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .child(self.page_header("Playback speed", SettingsPage::Main, None, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_2()
                    .pt_1()
                    .pb_2()
                    .child(
                        div()
                            .flex()
                            .justify_center()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{speed:.2}×")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(round_button(
                                "speed-down",
                                Icon::Minus,
                                Self::listener(cx, |this, _, cx| this.nudge_speed(-0.05, cx)),
                            ))
                            .child(slider)
                            .child(round_button(
                                "speed-up",
                                Icon::Plus,
                                Self::listener(cx, |this, _, cx| this.nudge_speed(0.05, cx)),
                            )),
                    )
                    .child(div().flex().gap(px(4.)).children(chips)),
            )
            .into_any_element()
    }

    pub(super) fn settings_panel(
        &self,
        state: &PlayerState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        // Above the dock's settings button, in line with the dock's edge.
        let (right, bottom) = (super::dock::BAR_EDGE, super::dock::DOCK_HEIGHT + 4.0);
        // Room above the dock, so long track lists scroll instead of running
        // off the top of the window.
        let max_height =
            (viewport.height / px(1.) - bottom - Self::title_bar_height(window) - 16.0).max(160.0);

        let page = match self.settings_page {
            SettingsPage::Main => self.main_page(state, cx),
            SettingsPage::Audio => self.audio_page(state, cx),
            SettingsPage::Subtitles => self.subtitles_page(state, cx),
            SettingsPage::SubtitleOptions => self.subtitle_options_page(state, cx),
            SettingsPage::Speed => self.speed_page(state, cx),
            SettingsPage::Chapters => self.chapters_page(state, cx),
        };

        // A new page slides in from the right going in, from the left coming
        // back, as it fades up. Keyed by page and opening, so it plays on
        // each change.
        let shift = if self.settings_page == SettingsPage::Main { -28.0 } else { 28.0 };
        let page_key = self.menu_opened * 8 + self.settings_page as u64;
        let page = div().child(page).with_animation(
            ElementId::NamedInteger("menu-page".into(), page_key),
            Animation::new(MENU_PAGE_SLIDE).with_easing(ease_out_quint()),
            move |el, delta| el.opacity(delta).ml(px(shift * (1.0 - delta))),
        );

        div()
            .id("settings-panel")
            .occlude()
            .absolute()
            .right(px(right))
            .bottom(px(bottom))
            .w(px(SETTINGS_WIDTH))
            .max_h(px(max_height))
            .overflow_y_scroll()
            .p(px(6.))
            .rounded(px(12.))
            .bg(rgba(0x000000eb))
            .border_1()
            .border_color(rgba(0xffffff33))
            .shadow(theme::menu_shadow())
            .child(page)
            // Opening: rises a little and fades in.
            .with_animation(
                ElementId::NamedInteger("menu-open".into(), self.menu_opened),
                Animation::new(MENU_RISE).with_easing(ease_out_quint()),
                move |el, delta| el.opacity(delta).bottom(px(bottom - 12.0 + 12.0 * delta)),
            )
    }

    pub(super) fn playlist_panel(
        &self,
        state: &PlayerState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entries = state.playlist.iter().enumerate().map(|(i, entry)| {
            let current = entry.current;
            div()
                .id(ElementId::named_usize("entry", i))
                .group("entry")
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(8.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::hover()))
                .when(current, |el| el.bg(theme::selected()))
                .child(
                    div()
                        .w(px(22.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .map(|el| {
                            if current {
                                el.child(icon(Icon::Play, 12.))
                            } else {
                                el.child(format!("{}", i + 1))
                            }
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .when(current, |el| el.font_weight(FontWeight::MEDIUM))
                        .child(entry.display_name()),
                )
                .child(div().invisible().group_hover("entry", |s| s.visible()).child(
                    icon_button(ElementId::named_usize("remove", i), Icon::Close, 12.).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(p) = this.player.as_ref() {
                                p.playlist_remove(i);
                            }
                        }),
                    ),
                ))
                .on_click(cx.listener(move |this, _, _, _| {
                    if let Some(p) = this.player.as_ref() {
                        p.playlist_play(i);
                    }
                }))
        });
        let count = state.playlist.len();

        div()
            .id("playlist-panel")
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(PLAYLIST_WIDTH))
            // Under the title bar, which runs across the top of the window.
            .pt(px(Self::title_bar_height(window)))
            .bg(theme::sidebar())
            .border_r_1()
            .border_color(theme::panel_border())
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Playlist"),
                            )
                            .child(div().text_xs().text_color(theme::text_muted()).child(
                                if count == 1 {
                                    "1 item".to_owned()
                                } else {
                                    format!("{count} items")
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(icon_button("playlist-add", Icon::Plus, 16.).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.prompt_open(true, window, cx)
                                }),
                            ))
                            .child(icon_button("playlist-close", Icon::Close, 16.).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_panel(Panel::Playlist, cx)
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .id("playlist-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .pb_2()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(entries),
            )
    }
}
