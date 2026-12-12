//! The Settings pane: like IINA's sidebar, it slides in from the right edge
//! of the player window, with categories as tabs and each category's options
//! in grouped cards. Changes apply immediately and are saved as they're made.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, BorrowAppContext as _, Context, ElementId,
    FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, ease_out_quint, img, prelude::FluentBuilder,
    px, rgba,
};

use super::panels::{Listener, stepper, switch};
use super::view::{icon, icon_button};
use super::{Panel, PlayerView, theme};
use crate::assets::Icon;
use crate::settings::{HIDE_DELAYS, Language, SEEK_STEPS, ScrollAction, Settings};
use crate::storage;
use crate::update::{self, Installer, Progress, UpdateStatus};

pub(super) const PANE_WIDTH: f32 = 380.0;
const SLIDE_IN: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Category {
    General,
    VideoAudio,
    Subtitles,
    Controls,
    Keyboard,
    About,
}

impl Category {
    const ALL: [Category; 6] = [
        Category::General,
        Category::VideoAudio,
        Category::Subtitles,
        Category::Controls,
        Category::Keyboard,
        Category::About,
    ];

    /// Short, to fit six tabs across the pane.
    fn name(self) -> &'static str {
        match self {
            Category::General => "General",
            Category::VideoAudio => "Video",
            Category::Subtitles => "Subtitles",
            Category::Controls => "Controls",
            Category::Keyboard => "Keys",
            Category::About => "About",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Category::General => Icon::Settings,
            Category::VideoAudio => Icon::Film,
            Category::Subtitles => Icon::Subtitles,
            Category::Controls => Icon::Mouse,
            Category::Keyboard => Icon::Keyboard,
            Category::About => Icon::Info,
        }
    }
}

/// Changes the settings, saves them, and lets every view react.
fn update(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    cx.update_global::<Settings, _>(|settings, _| change(settings));
    cx.global::<Settings>().save();
}

/// A click handler that changes the settings.
fn set(change: impl Fn(&mut Settings) + 'static) -> Listener {
    Box::new(move |_, _, cx| update(cx, &change))
}

impl PlayerView {
    fn category_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = Category::ALL.into_iter().map(|category| {
            let active = self.prefs_category == category;
            div()
                .id(category.name())
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .py_2()
                .rounded(px(8.))
                .cursor_pointer()
                .text_xs()
                .when(active, |el| el.bg(theme::selected()).font_weight(FontWeight::MEDIUM))
                .when(!active, |el| {
                    el.text_color(theme::text_muted()).hover(|s| s.bg(theme::hover()))
                })
                .child(icon(category.icon(), 18.))
                .child(category.name())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.prefs_category = category;
                    cx.notify();
                }))
        });
        div().flex().gap_1().px_3().pb_3().children(tabs)
    }

    pub(super) fn preferences_pane(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let settings = cx.global::<Settings>().clone();
        let groups = match self.prefs_category {
            Category::General => general(&settings),
            Category::VideoAudio => video_audio(&settings),
            Category::Subtitles => subtitles(&settings),
            Category::Controls => controls(&settings),
            Category::Keyboard => keyboard(),
            Category::About => self.about(window, cx),
        };
        div()
            .id("preferences-pane")
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(PANE_WIDTH))
            // Clear of the window buttons, which sit over its top edge.
            .pt(px(Self::title_bar_height(window)))
            .bg(theme::sidebar())
            .border_l_1()
            .border_color(theme::panel_border())
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .pt_3()
                    .pb_3()
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child("Settings"))
                    .child(icon_button("preferences-close", Icon::Close, 16.).on_click(
                        cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Preferences, cx)),
                    )),
            )
            .child(self.category_tabs(cx))
            .child(
                div()
                    .id("preferences-content")
                    .flex_1()
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(theme::panel_border())
                    .child(div().px_4().pt_4().pb_6().flex().flex_col().gap_5().children(groups)),
            )
            // Slide in from the right edge each time it opens.
            .with_animation(
                ElementId::NamedInteger("preferences-slide".into(), self.prefs_opened),
                Animation::new(SLIDE_IN).with_easing(ease_out_quint()),
                |el, delta| el.right(px(-PANE_WIDTH * (1.0 - delta))),
            )
    }
}

fn general(settings: &Settings) -> Vec<AnyElement> {
    vec![
        group(
            "Playback",
            vec![
                row(
                    "Resume where you left off",
                    "Continue each file from where you stopped.",
                    switch(
                        "resume",
                        settings.resume_playback,
                        set(|s| s.resume_playback = !s.resume_playback),
                    ),
                ),
                row(
                    "Fit the window to the video",
                    "Match the window to the video's shape when it opens.",
                    switch(
                        "fit-window",
                        settings.fit_window_to_video,
                        set(|s| s.fit_window_to_video = !s.fit_window_to_video),
                    ),
                ),
            ],
        ),
        group(
            "History",
            vec![
                row(
                    "Remember recent files",
                    "List them on the welcome screen.",
                    switch(
                        "remember-recent",
                        settings.remember_recent,
                        set(|s| s.remember_recent = !s.remember_recent),
                    ),
                ),
                if storage::has_login() {
                    row(
                        "Xtream sign-in",
                        "Forget the server, username and password kept for the Open dialog.",
                        text_button("forget-login", "Forget", |_, _, cx| {
                            storage::forget_login();
                            // Re-renders the pane, without the button.
                            update(cx, |_| {});
                        }),
                    )
                } else {
                    row("Xtream sign-in", "None kept.", div())
                },
                row(
                    "Recent files",
                    "Forget every file in the list.",
                    text_button("clear-recent", "Clear", |_, _, cx| {
                        storage::clear_recent(&mut Vec::new());
                        // Settings observers reload the list, so the welcome
                        // screen empties straight away.
                        update(cx, |_| {});
                    }),
                ),
            ],
        ),
    ]
}

fn video_audio(settings: &Settings) -> Vec<AnyElement> {
    let volume = settings.default_volume;
    vec![
        group(
            "Video",
            vec![row(
                "Hardware decoding",
                "Decode on the GPU. Turn off if videos glitch.",
                switch(
                    "hwdec",
                    settings.hardware_decoding,
                    set(|s| s.hardware_decoding = !s.hardware_decoding),
                ),
            )],
        ),
        group(
            "Audio",
            vec![
                row(
                    "Starting volume",
                    "The volume Inari opens with.",
                    stepper(
                        "default-volume",
                        format!("{volume}%"),
                        set(|s| s.default_volume = s.default_volume.saturating_sub(5)),
                        set(|s| s.default_volume = (s.default_volume + 5).min(100)),
                        (volume != 100).then(|| set(|s| s.default_volume = 100)),
                    ),
                ),
                stacked_row(
                    "Preferred language",
                    "Picked when a file has several audio tracks.",
                    language_picker("audio-language", settings.audio_language, |s, l| {
                        s.audio_language = l;
                    }),
                ),
            ],
        ),
    ]
}

fn subtitles(settings: &Settings) -> Vec<AnyElement> {
    let size = settings.subtitle_size;
    vec![
        group(
            "Loading",
            vec![
                row(
                    "Load subtitle files automatically",
                    "Ones next to the video that share its name.",
                    switch(
                        "sub-auto",
                        settings.auto_load_subtitles,
                        set(|s| s.auto_load_subtitles = !s.auto_load_subtitles),
                    ),
                ),
                stacked_row(
                    "Preferred language",
                    "Picked when a file has subtitles in it.",
                    language_picker("sub-language", settings.subtitle_language, |s, l| {
                        s.subtitle_language = l;
                    }),
                ),
            ],
        ),
        group(
            "Appearance",
            vec![row(
                "Default size",
                "Subtitle size for every file.",
                stepper(
                    "default-sub-size",
                    format!("{size}%"),
                    set(|s| s.subtitle_size = s.subtitle_size.saturating_sub(5).max(50)),
                    set(|s| s.subtitle_size = (s.subtitle_size + 5).min(300)),
                    (size != 100).then(|| set(|s| s.subtitle_size = 100)),
                ),
            )],
        ),
    ]
}

fn controls(settings: &Settings) -> Vec<AnyElement> {
    let seek = segmented(
        "seek-step",
        SEEK_STEPS
            .iter()
            .map(|&step| {
                (format!("{step}s"), settings.seek_step == step, set(move |s| s.seek_step = step))
            })
            .collect(),
    );
    let scroll = segmented(
        "scroll",
        ScrollAction::ALL
            .iter()
            .map(|&action| {
                (
                    action.name().to_owned(),
                    settings.scroll_action == action,
                    set(move |s| s.scroll_action = action),
                )
            })
            .collect(),
    );
    let hide = segmented(
        "hide-after",
        HIDE_DELAYS
            .iter()
            .map(|&secs| {
                (
                    format!("{secs}s"),
                    settings.hide_controls_after == secs,
                    set(move |s| s.hide_controls_after = secs),
                )
            })
            .collect(),
    );
    vec![
        group("Seeking", vec![stacked_row("Seek step", "How far ← and → jump.", seek)]),
        group(
            "Mouse",
            vec![stacked_row("Scroll wheel", "What scrolling over the video does.", scroll)],
        ),
        group(
            "Interface",
            vec![
                stacked_row("Hide controls after", "Without mouse movement.", hide),
                row(
                    "Show remaining time",
                    "Time left instead of the duration.",
                    switch(
                        "remaining",
                        settings.show_remaining_time,
                        set(|s| s.show_remaining_time = !s.show_remaining_time),
                    ),
                ),
            ],
        ),
    ]
}

fn keyboard() -> Vec<AnyElement> {
    let secondary = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };
    let shortcut_row = |label: &'static str, keys: Vec<String>| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py(px(8.))
            .child(div().text_sm().child(label))
            .child(div().flex().flex_none().gap_1().children(keys.into_iter().map(key_cap)))
            .into_any_element()
    };
    let keys = |keys: &[&str]| keys.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>();
    let with_secondary = |key: &str| vec![format!("{secondary} {key}")];
    vec![
        group(
            "Playback",
            vec![
                shortcut_row("Play / pause", keys(&["Space", "K"])),
                shortcut_row("Seek", keys(&["←", "→"])),
                shortcut_row("Seek 30 seconds", keys(&["Shift ←", "Shift →"])),
                shortcut_row("Step one frame", keys(&[",", "."])),
                shortcut_row("Slower / faster", keys(&["[", "]"])),
                shortcut_row("Normal speed", keys(&["Backspace"])),
                shortcut_row("Loop", keys(&["L"])),
                shortcut_row("Previous / next file", keys(&["PgUp", "PgDn"])),
            ],
        ),
        group(
            "Audio & video",
            vec![
                shortcut_row("Volume", keys(&["↑", "↓"])),
                shortcut_row("Mute", keys(&["M"])),
                shortcut_row("Next audio track", keys(&["A"])),
                shortcut_row("Flip horizontally", keys(&["H"])),
                shortcut_row("Fullscreen", keys(&["F", "Enter"])),
                shortcut_row("Screenshot", keys(&["S"])),
            ],
        ),
        group(
            "Subtitles",
            vec![
                shortcut_row("Next subtitle track", keys(&["J"])),
                shortcut_row("Show / hide subtitles", keys(&["V"])),
                shortcut_row("Subtitle delay", keys(&["Z", "X"])),
            ],
        ),
        group(
            "Live TV",
            vec![
                shortcut_row("Programme guide", keys(&["Tab", "G"])),
                shortcut_row("Guide: up or down a channel", keys(&["↑", "↓"])),
                shortcut_row("Guide: details, then watch", keys(&["Enter"])),
                shortcut_row("Channel list", keys(&["P"])),
                shortcut_row("Previous / next channel", keys(&["PgUp", "PgDn"])),
                shortcut_row("Last channel watched", keys(&["B"])),
                shortcut_row("Favourite this channel", with_secondary("D")),
            ],
        ),
        group(
            "Window",
            vec![
                shortcut_row("Playlist", keys(&["P"])),
                shortcut_row("Quick settings menu", keys(&["T"])),
                shortcut_row("Settings", with_secondary(",")),
                shortcut_row("Open file", with_secondary("O")),
                shortcut_row("Quit", with_secondary("Q")),
            ],
        ),
    ]
}

/// A setting whose control is too wide to sit beside its name in the pane:
/// the name and explanation, with the control underneath.
fn stacked_row(
    label: &'static str,
    description: &'static str,
    control: impl IntoElement,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .py(px(10.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_sm().child(label))
                .child(div().text_xs().text_color(theme::text_muted()).child(description)),
        )
        .child(control)
        .into_any_element()
}

/// A titled card of rows, separated by thin rules.
fn group(title: &'static str, rows: Vec<AnyElement>) -> AnyElement {
    let rows = rows.into_iter().enumerate().map(|(i, row)| {
        div().when(i > 0, |el| el.border_t_1().border_color(theme::panel_border())).child(row)
    });
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .px_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(title.to_uppercase()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(px(10.))
                .bg(theme::panel())
                .border_1()
                .border_color(theme::panel_border())
                .children(rows),
        )
        .into_any_element()
}

/// A setting: its name and a one-line explanation, with the control on the right.
fn row(label: &'static str, description: &'static str, control: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .px_3()
        .py(px(10.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(div().text_sm().child(label))
                .child(div().text_xs().text_color(theme::text_muted()).child(description)),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// Mutually exclusive choices side by side; the selected one is filled.
fn segmented(id: &'static str, options: Vec<(String, bool, Listener)>) -> impl IntoElement {
    let buttons = options.into_iter().enumerate().map(|(i, (label, active, on_click))| {
        div()
            .id(ElementId::NamedChild(Box::new(ElementId::Name(id.into())), i.to_string().into()))
            .min_w(px(44.))
            .flex()
            .justify_center()
            .px_3()
            .py(px(5.))
            .rounded(px(7.))
            .cursor_pointer()
            .text_xs()
            .when(active, |el| {
                el.bg(theme::active())
                    .text_color(theme::on_active())
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!active, |el| el.hover(|s| s.bg(theme::pressed())))
            .child(label)
            .on_click(on_click)
    });
    let track =
        div().flex().gap(px(2.)).p(px(2.)).rounded(px(9.)).bg(theme::hover()).children(buttons);
    // A row wrapper keeps the track as wide as its options, not the whole card.
    div().flex().child(track)
}

/// `‹ English ›`: steps through the languages.
fn language_picker(
    id: &'static str,
    current: Language,
    assign: fn(&mut Settings, Language),
) -> impl IntoElement {
    let index = Language::ALL.iter().position(|l| *l == current).unwrap_or(0);
    let count = Language::ALL.len();
    let pick = move |offset: usize| {
        let language = Language::ALL[(index + offset) % count];
        set(move |s| assign(s, language))
    };
    let child_id = |suffix: &'static str| {
        ElementId::NamedChild(Box::new(ElementId::Name(id.into())), suffix.into())
    };
    let arrow = |suffix: &'static str, glyph: Icon, on_click: Listener| {
        div()
            .id(child_id(suffix))
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::pressed()))
            .child(icon(glyph, 14.))
            .on_click(on_click)
    };
    div()
        .flex()
        .items_center()
        .justify_between()
        .p(px(2.))
        .rounded(px(9.))
        .bg(theme::hover())
        .child(arrow("prev", Icon::ChevronLeft, pick(count - 1)))
        .child(
            div()
                .flex_1()
                .flex()
                .justify_center()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(current.name()),
        )
        .child(arrow("next", Icon::ChevronRight, pick(1)))
}

fn text_button(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_3()
        .py(px(5.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .bg(theme::hover())
        .hover(|s| s.bg(theme::pressed()))
        .child(label)
        .on_click(on_click)
}

fn key_cap(key: String) -> impl IntoElement {
    div()
        .min_w(px(26.))
        .flex()
        .justify_center()
        .px(px(7.))
        .py(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme::panel_border())
        .bg(theme::hover())
        .text_xs()
        .child(SharedString::from(key))
}

/// The app icon, decoded once and shared by every render of the About tab.
fn app_icon() -> Arc<gpui::Image> {
    static ICON: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    ICON.get_or_init(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../../assets/icon/inari-256.png").to_vec(),
        ))
    })
    .clone()
}

impl PlayerView {
    fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        let Some(repo) = update::github_repo() else {
            self.update_status = UpdateStatus::NotPublished;
            cx.notify();
            return;
        };
        self.update_status = UpdateStatus::Checking;
        cx.notify();
        self.update_task = Some(cx.spawn(async move |this, cx| {
            let status = cx.background_executor().spawn(async move { update::check(repo) }).await;
            let _ = this.update(cx, |this, cx| {
                this.update_status = status;
                cx.notify();
            });
        }));
    }

    /// Downloads the new installer, checks it, starts it and quits so it
    /// can replace this copy. The installer reopens Inari when it's done.
    fn start_update(&mut self, version: String, installer: Installer, cx: &mut Context<Self>) {
        use futures::FutureExt as _;

        let progress = Arc::new(Progress { received: 0.into(), total: installer.size });
        self.download_started = Some(Instant::now());
        self.download_fill.set((0.0, Instant::now()));
        self.update_status = UpdateStatus::Downloading { version, progress: progress.clone() };
        cx.notify();
        self.update_task = Some(cx.spawn(async move |this, cx| {
            let mut download = cx
                .background_executor()
                .spawn(async move { update::download(&installer, &progress) })
                .fuse();
            // Redraw the progress bar until the download finishes.
            let result = loop {
                let mut tick = cx.background_executor().timer(Duration::from_millis(200)).fuse();
                futures::select! {
                    result = download => break result,
                    _ = tick => {
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                match result.and_then(|path| update::run_installer(&path)) {
                    Ok(()) => {
                        this.update_status = UpdateStatus::Installing;
                        this.shutdown();
                        cx.quit();
                    }
                    Err(err) => this.update_status = UpdateStatus::Failed(format!("{err:#}")),
                }
                cx.notify();
            });
        }));
    }

    fn about(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let repo = update::github_repo();
        let mut sections = vec![about_header(), self.update_card(window, cx)];
        if let Some(repo) = repo {
            sections.push(about_links(repo));
        }
        sections
    }

    /// The software update card: what's happening, with whatever it offers
    /// on the right, and while downloading, a progress bar under it.
    fn update_card(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let repo = update::github_repo();
        let check = |label: &'static str, this: &Self, cx: &mut Context<Self>| {
            Some(text_button("update-check", label, this.check_listener(cx)).into_any_element())
        };
        let (badge, title, detail, control): (Badge, SharedString, SharedString, _) =
            match &self.update_status {
                UpdateStatus::Idle | UpdateStatus::NotPublished if repo.is_none() => (
                    Badge::Idle,
                    "Updates".into(),
                    "Update checks start once Inari is published on GitHub.".into(),
                    None,
                ),
                UpdateStatus::Idle => (
                    Badge::Idle,
                    "Updates".into(),
                    "See whether a newer version is out.".into(),
                    check("Check now", self, cx),
                ),
                UpdateStatus::Checking => (
                    Badge::Checking,
                    "Checking for updates…".into(),
                    "Asking GitHub for the latest release.".into(),
                    None,
                ),
                UpdateStatus::UpToDate => (
                    Badge::UpToDate,
                    "You're up to date".into(),
                    format!("Inari {} is the latest version.", update::VERSION).into(),
                    check("Check again", self, cx),
                ),
                UpdateStatus::Available { version, installer } => {
                    let detail = match installer {
                        Some(installer) => format!(
                            "You have {} · {} download",
                            update::VERSION,
                            megabytes(installer.size)
                        ),
                        None => format!("You have {}.", update::VERSION),
                    };
                    let control = match (installer, repo) {
                        (Some(installer), _) => {
                            let (version, installer) = (version.clone(), installer.clone());
                            Some(
                                primary_button(
                                    "update-install",
                                    Icon::Download,
                                    "Update",
                                    cx.listener(move |this, _, _, cx| {
                                        this.start_update(version.clone(), installer.clone(), cx);
                                    }),
                                )
                                .into_any_element(),
                            )
                        }
                        (None, Some(repo)) => {
                            let page = update::releases_page(repo);
                            Some(
                                primary_button("update-page", Icon::Download, "Download", {
                                    move |_, _, cx: &mut App| cx.open_url(&page)
                                })
                                .into_any_element(),
                            )
                        }
                        (None, None) => None,
                    };
                    (
                        Badge::Available,
                        format!("Version {version} is available").into(),
                        detail.into(),
                        control,
                    )
                }
                UpdateStatus::Downloading { version, progress } => {
                    let fraction = self.glide_download(progress.fraction(), window);
                    (
                        Badge::Downloading(fraction),
                        format!("Downloading version {version}").into(),
                        "Inari closes, updates and reopens when it's done.".into(),
                        Some(
                            div()
                                .flex_none()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{}%", (fraction * 100.0).round()))
                                .into_any_element(),
                        ),
                    )
                }
                UpdateStatus::Installing => (
                    Badge::Installing,
                    "Installing the update".into(),
                    "Inari reopens when it's done.".into(),
                    None,
                ),
                UpdateStatus::NoReleases => (
                    Badge::Idle,
                    "No releases yet".into(),
                    "Nothing has been published on GitHub so far.".into(),
                    check("Check again", self, cx),
                ),
                UpdateStatus::NotPublished => (
                    Badge::Idle,
                    "Updates".into(),
                    "Update checks start once Inari is published on GitHub.".into(),
                    None,
                ),
                UpdateStatus::Failed(err) => (
                    Badge::Failed,
                    "Something went wrong".into(),
                    err.clone().into(),
                    check("Try again", self, cx),
                ),
            };
        let available = matches!(self.update_status, UpdateStatus::Available { .. });

        let status = div()
            .flex()
            .items_center()
            .gap_3()
            .child(badge.render())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            // A new version reads as good news.
                            .when(available, |el| el.text_color(theme::success()))
                            .child(title),
                    )
                    .child(div().text_xs().text_color(theme::text_muted()).child(detail)),
            )
            .children(control);

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(12.))
            .bg(theme::panel())
            .border_1()
            .border_color(theme::panel_border())
            .child(status)
            .children(self.download_progress(window))
            .into_any_element()
    }

    /// While an update downloads: a bar that glides as data arrives, the
    /// amount so far and, once it can tell, the speed and time left.
    fn download_progress(&self, window: &Window) -> Option<AnyElement> {
        let UpdateStatus::Downloading { progress, .. } = &self.update_status else {
            return None;
        };
        let fraction = self.glide_download(progress.fraction(), window);
        let received = progress.received();
        let elapsed = self.download_started.map_or(0.0, |at| at.elapsed().as_secs_f64());
        // An average over the whole download: steadier than the last chunk.
        let rate = if elapsed > 1.0 { received as f64 / elapsed } else { 0.0 };
        let pace = (rate > 0.0).then(|| {
            let left = progress.total.saturating_sub(received) as f64 / rate;
            format!("{}/s · {}", megabytes(rate as u64), time_left(left))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().h(px(6.)).w_full().rounded_full().bg(rgba(0xffffff26)).child(
                    div().h_full().w(gpui::relative(fraction)).rounded_full().bg(theme::active()),
                ))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(format!("{} of {}", megabytes(received), megabytes(progress.total)))
                        .children(pace),
                )
                .into_any_element(),
        )
    }

    /// The download as drawn: it eases toward the real amount every frame,
    /// so the bar glides instead of jumping each time a chunk arrives.
    fn glide_download(&self, target: f32, window: &Window) -> f32 {
        let (shown, at) = self.download_fill.get();
        // Called more than once a frame; only move on once per frame.
        if at.elapsed() < Duration::from_millis(4) {
            return shown;
        }
        let dt = at.elapsed().as_secs_f32().min(0.1);
        let next = if target < shown {
            target
        } else {
            shown + (target - shown) * (1.0 - (-dt / FILL_EASE_SECS).exp())
        };
        self.download_fill.set((next, Instant::now()));
        if (target - next).abs() > 0.001 {
            window.request_animation_frame();
        }
        next
    }

    fn check_listener(&self, cx: &mut Context<Self>) -> Listener {
        Box::new(cx.listener(|this, _, _, cx| this.check_for_updates(cx)))
    }
}

/// Time constant of the download bar's easing, in seconds.
const FILL_EASE_SECS: f32 = 0.15;

/// The round mark at the start of the update card, showing its state.
#[derive(Clone, Copy)]
enum Badge {
    Idle,
    Checking,
    UpToDate,
    Available,
    /// With how much has arrived, drawn as a ring filling around the arrow.
    Downloading(f32),
    Installing,
    Failed,
}

impl Badge {
    fn render(self) -> AnyElement {
        const SIZE: f32 = 36.0;
        let glyph = |glyph: Icon, color: gpui::Rgba| {
            gpui::svg().path(glyph.path()).size(px(18.)).flex_none().text_color(color)
        };
        let circle = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(SIZE))
            .rounded_full();
        match self {
            Badge::Idle => circle.bg(theme::hover()).child(glyph(Icon::Refresh, theme::text())),
            Badge::Checking => {
                circle.bg(theme::hover()).child(glyph(Icon::Refresh, theme::text()).with_animation(
                    "update-spin",
                    Animation::new(Duration::from_millis(900)).repeat(),
                    |svg, delta| {
                        svg.with_transformation(gpui::Transformation::rotate(gpui::percentage(
                            delta,
                        )))
                    },
                ))
            }
            Badge::UpToDate => circle.bg(theme::hover()).child(glyph(Icon::Check, theme::text())),
            Badge::Available => {
                circle.bg(theme::success_wash()).child(glyph(Icon::Download, theme::success()))
            }
            Badge::Downloading(fraction) => circle
                .child(
                    gpui::canvas(
                        |_, _, _| {},
                        move |bounds, (), window, _| {
                            let radius = bounds.size.width / px(1.) / 2.0 - 1.5;
                            let center = bounds.center();
                            if let Some(track) = arc(center, radius, 1.0) {
                                window.paint_path(track, rgba(0xffffff26));
                            }
                            if let Some(done) = arc(center, radius, fraction) {
                                window.paint_path(done, theme::active());
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(glyph(Icon::Download, theme::text())),
            Badge::Installing => {
                circle.bg(theme::hover()).child(glyph(Icon::Restart, theme::text()))
            }
            Badge::Failed => {
                circle.bg(theme::danger_wash()).child(glyph(Icon::Alert, theme::danger()))
            }
        }
        .into_any_element()
    }
}

/// A clockwise arc from the top of a circle, covering `fraction` of it.
fn arc(
    center: gpui::Point<gpui::Pixels>,
    radius: f32,
    fraction: f32,
) -> Option<gpui::Path<gpui::Pixels>> {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.001 {
        return None;
    }
    let steps = ((fraction * 72.0).ceil() as usize).max(2);
    let mut path = gpui::PathBuilder::stroke(px(2.5));
    for i in 0..=steps {
        let angle = -std::f32::consts::FRAC_PI_2
            + std::f32::consts::TAU * fraction * i as f32 / steps as f32;
        let point =
            gpui::point(center.x + px(radius * angle.cos()), center.y + px(radius * angle.sin()));
        if i == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    path.build().ok()
}

/// The app, its version and what it is, at the top of the About tab.
fn about_header() -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap_4()
        .p_4()
        .rounded(px(12.))
        .bg(theme::panel())
        .border_1()
        .border_color(theme::panel_border())
        .child(img(app_icon()).size(px(56.)).flex_none())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .text_size(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Inari"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_muted())
                                .child(format!("v{}", update::VERSION)),
                        ),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("The modern video player."),
                ),
        )
        .into_any_element()
}

/// Links to the project, and the small print.
fn about_links(repo: &str) -> AnyElement {
    let chip = |id: &'static str, label: &'static str, url: String| {
        div()
            .id(id)
            .h(px(28.))
            .px_3()
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(theme::panel_border())
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_muted())
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover()).text_color(theme::text()))
            .child(label)
            .on_click(move |_, _, cx| cx.open_url(&url))
    };
    let source = update::source_page(repo);
    div()
        .flex()
        .flex_col()
        .gap_3()
        .px_1()
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(chip("about-github", "GitHub", source.clone()))
                .child(chip("about-releases", "Release notes", update::releases_page(repo)))
                .child(chip("about-issues", "Report a problem", format!("{source}/issues"))),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme::text_muted())
                .child("GPL-3.0 License · © 2026 etherloper"),
        )
        .into_any_element()
}

/// The one button worth drawing the eye to: solid white, with an icon.
pub(super) fn primary_button(
    id: &'static str,
    glyph: Icon,
    label: &'static str,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .h(px(30.))
        .px_3()
        .rounded_full()
        .cursor_pointer()
        .bg(theme::active())
        .text_color(theme::on_active())
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|s| s.opacity(0.85))
        .child(gpui::svg().path(glyph.path()).size(px(14.)).text_color(theme::on_active()))
        .child(label)
        .on_click(on_click)
}

/// "12.3 MB"
fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

/// "8 s left", "3 min left"
fn time_left(seconds: f64) -> String {
    let seconds = seconds.ceil().max(1.0) as u64;
    if seconds < 60 {
        format!("{seconds} s left")
    } else {
        format!("{} min left", seconds.div_ceil(60))
    }
}
