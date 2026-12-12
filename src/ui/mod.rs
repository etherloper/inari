//! The player window: state, mpv event plumbing and user actions. Rendering
//! lives in `view.rs`.

mod dock;
mod failure;
mod hold;
mod open_dialog;
mod osd;
mod panels;
mod prefs;
mod scrollbar;
mod text_field;
mod theme;
mod titlebar;
mod tv;
mod view;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, Bounds, Context, FocusHandle, KeyBinding, PathPromptOptions, Pixels,
    Point, RenderImage, SharedString, Subscription, Task, Window, actions, px, size,
};
use smallvec::smallvec;

use crate::assets::Icon;
use crate::player::{Notice, Player, PlayerConfig, TrackKind, VideoTarget, format_time, is_url};
use crate::settings::Settings;
use crate::storage;
use crate::video::Frame;
use osd::{Osd, Phase as OsdPhase};

actions!(
    inari,
    [
        TogglePause,
        SeekForward,
        SeekBackward,
        SeekForwardLong,
        SeekBackwardLong,
        VolumeUp,
        VolumeDown,
        ToggleMute,
        ToggleFullscreen,
        ExitFullscreen,
        SpeedUp,
        SpeedDown,
        SpeedReset,
        OpenFile,
        OpenUrl,
        PasteUrl,
        ConfirmUrl,
        CancelUrl,
        NextFile,
        PrevFile,
        CycleSubtitle,
        CycleAudio,
        ToggleSubtitles,
        ToggleLoop,
        ToggleFlip,
        SubDelayMinus,
        SubDelayPlus,
        FrameStep,
        FrameBackStep,
        TogglePlaylist,
        ToggleTracks,
        ToggleGuide,
        PreviousChannel,
        ToggleFavourite,
        Screenshot,
        OpenSettings,
        Quit,
    ]
);

const CONTEXT: &str = "Player";
/// The Open URL dialog's key context. While it's up the player takes
/// `DIALOG_CONTEXT_ROOT` instead of `CONTEXT`: its single-key shortcuts
/// would otherwise swallow what's typed.
const DIALOG_CONTEXT: &str = "UrlDialog";
const DIALOG_CONTEXT_ROOT: &str = "PlayerUnderDialog";

/// mpv-style defaults. "secondary" is Cmd on macOS and Ctrl elsewhere.
pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(CONTEXT);
    vec![
        KeyBinding::new("space", TogglePause, ctx),
        KeyBinding::new("k", TogglePause, ctx),
        KeyBinding::new("right", SeekForward, ctx),
        KeyBinding::new("left", SeekBackward, ctx),
        KeyBinding::new("shift-right", SeekForwardLong, ctx),
        KeyBinding::new("shift-left", SeekBackwardLong, ctx),
        KeyBinding::new("up", VolumeUp, ctx),
        KeyBinding::new("down", VolumeDown, ctx),
        KeyBinding::new("m", ToggleMute, ctx),
        KeyBinding::new("f", ToggleFullscreen, ctx),
        KeyBinding::new("enter", ToggleFullscreen, ctx),
        KeyBinding::new("escape", ExitFullscreen, ctx),
        KeyBinding::new("]", SpeedUp, ctx),
        KeyBinding::new("[", SpeedDown, ctx),
        KeyBinding::new("backspace", SpeedReset, ctx),
        KeyBinding::new("secondary-o", OpenFile, ctx),
        KeyBinding::new("secondary-u", OpenUrl, ctx),
        KeyBinding::new("secondary-v", PasteUrl, ctx),
        KeyBinding::new("pagedown", NextFile, ctx),
        KeyBinding::new("pageup", PrevFile, ctx),
        KeyBinding::new("j", CycleSubtitle, ctx),
        KeyBinding::new("a", CycleAudio, ctx),
        KeyBinding::new("v", ToggleSubtitles, ctx),
        KeyBinding::new("l", ToggleLoop, ctx),
        KeyBinding::new("h", ToggleFlip, ctx),
        KeyBinding::new("z", SubDelayMinus, ctx),
        KeyBinding::new("x", SubDelayPlus, ctx),
        KeyBinding::new(".", FrameStep, ctx),
        KeyBinding::new(",", FrameBackStep, ctx),
        KeyBinding::new("p", TogglePlaylist, ctx),
        KeyBinding::new("t", ToggleTracks, ctx),
        KeyBinding::new("g", ToggleGuide, ctx),
        KeyBinding::new("tab", ToggleGuide, ctx),
        KeyBinding::new("b", PreviousChannel, ctx),
        KeyBinding::new("secondary-d", ToggleFavourite, ctx),
        KeyBinding::new("s", Screenshot, ctx),
        KeyBinding::new("secondary-q", Quit, ctx),
        KeyBinding::new("secondary-,", OpenSettings, ctx),
        KeyBinding::new("enter", ConfirmUrl, Some(DIALOG_CONTEXT)),
        KeyBinding::new("escape", CancelUrl, Some(DIALOG_CONTEXT)),
    ]
    .into_iter()
    .chain(text_field::key_bindings())
    .chain(tv::key_bindings())
    .chain(tv::guide::key_bindings())
    .chain(open_dialog::key_bindings())
    .collect()
}

/// How long the controls stay up without mouse movement (a setting).
fn hide_controls_after(cx: &App) -> Duration {
    Duration::from_secs(u64::from(cx.global::<Settings>().hide_controls_after))
}
/// How long the control dock takes to fade in and out.
/// The controls fade in and out slowly while the pointer is over the
/// window, and get out of the way quickly when it leaves.
const CONTROLS_FADE: Duration = Duration::from_millis(480);
const CONTROLS_LEAVE_FADE: Duration = Duration::from_millis(140);
/// How long to gather mpv events before redrawing, when mpv draws the video.
const EVENT_BATCH: Duration = Duration::from_millis(50);
/// The black cover over the video stays a moment after mpv's output comes
/// up (its first frame may still be on the way), then fades out.
const COVER_HOLD: Duration = Duration::from_millis(80);
const COVER_FADE: Duration = Duration::from_millis(220);
/// The longest the window stays dark waiting for a file to load.
const OPENING_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    None,
    Playlist,
    Tracks,
    /// The Settings pane on the right.
    Preferences,
}

/// Pages of the settings menu: the main list and the sub-pages it opens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    Main,
    Audio,
    Subtitles,
    SubtitleOptions,
    Speed,
    Chapters,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Seek,
    Volume,
    /// The speed slider inside the settings panel.
    PanelSpeed,
}

enum Wake {
    Events,
    Frame,
}

pub struct PlayerView {
    player: Option<Player>,
    /// The native window mpv draws into, under the transparent UI. Declared
    /// after `player` so mpv lets go of it before it's destroyed.
    #[cfg(windows)]
    video_host: Option<crate::video_host::VideoHost>,
    /// When mpv's video output came up, to fade out the black cover that
    /// hides the empty host until then.
    video_ready_at: Option<Instant>,
    /// A file is on its way in from an idle player (say, opened from File
    /// Explorer). Until it loads the window stays dark instead of flashing
    /// the welcome screen.
    opening: bool,
    opening_task: Option<Task<()>>,
    /// The window's size when the player last went empty, and the size the
    /// user has since given the empty window. Only the latter is remembered
    /// for next time, so sizing the window to a video doesn't stick.
    empty_since: Option<gpui::WindowBounds>,
    empty_bounds: Option<gpui::WindowBounds>,
    focus: FocusHandle,
    startup_error: Option<SharedString>,
    frame: Option<Arc<RenderImage>>,
    /// Frames replaced since the last paint; their GPU textures are freed on
    /// the next render, once nothing draws them any more.
    retired: Vec<Arc<RenderImage>>,
    controls_visible: bool,
    last_activity: Instant,
    hide_task: Option<Task<()>>,
    hovering_controls: bool,
    /// Pointer over the dock's volume pill, which reveals its slider.
    hovering_volume: bool,
    /// Whether the dock's volume slider is open, and a counter bumped each
    /// time that flips, restarting its slide animation.
    volume_open: bool,
    volume_generation: u64,
    /// When `volume_open` last flipped. The slide only plays just after
    /// that: when the dock comes back after hiding it is rebuilt, and an
    /// animation keyed only by generation would replay its last slide.
    volume_changed: Option<Instant>,
    /// Whether the pointer is over the window; the dock hides when it leaves.
    pointer_inside: bool,
    /// The dock's visibility as of the last render, to detect when it changes.
    controls_was_shown: bool,
    /// Bumped whenever the dock starts fading in or out, restarting the animation.
    controls_generation: u64,
    /// Set once a fade-out has finished, so the dock can leave the tree.
    controls_faded_out: bool,
    controls_fade_task: Option<Task<()>>,
    /// How long the current fade of the controls takes.
    controls_fade: Duration,
    drag: Option<Drag>,
    seek_preview: Option<f32>,
    seek_hover: Option<f32>,
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    panel_speed_bounds: Rc<Cell<Bounds<Pixels>>>,
    show_remaining: bool,
    panel: Panel,
    settings_page: SettingsPage,
    prefs_category: prefs::Category,
    /// Bumped each time the Settings pane opens, replaying its slide-in.
    prefs_opened: u64,
    /// Bumped each time the settings menu opens, replaying its rise.
    menu_opened: u64,
    update_status: crate::update::UpdateStatus,
    update_task: Option<Task<()>>,
    /// When the update download began, for its speed, and how far its bar
    /// is drawn (see `glide_download`).
    download_started: Option<Instant>,
    download_fill: Cell<(f32, Instant)>,
    /// Whether the sign-in form said to keep the account it's signing in
    /// to; None when it was opened some other way.
    remember_login: Option<bool>,
    /// Why the channel or stream isn't playing, over the picture.
    failure: Option<failure::Failure>,
    reconnect: failure::Reconnect,
    osd: Option<Osd>,
    osd_phase: OsdPhase,
    /// Bumped whenever the OSD starts fading in or out, restarting the animation.
    osd_generation: u64,
    osd_task: Option<Task<()>>,
    /// The play or pause symbol flashing in the middle after a toggle.
    play_flash: Option<Icon>,
    play_flash_generation: u64,
    play_flash_task: Option<Task<()>>,
    /// A press at an edge of the picture, rewinding or fast-forwarding
    /// while held.
    hold: Option<hold::Hold>,
    hold_epoch: u64,
    hold_ended_at: Option<Instant>,
    recent: Vec<PathBuf>,
    /// The channel playlist playing, with its guide.
    tv: Option<tv::Tv>,
    /// Reading a playlist that may list TV channels.
    playlist_task: Option<Task<()>>,
    /// The Open URL dialog's address field, while the dialog is up.
    open_dialog: Option<open_dialog::OpenDialog>,
    scroll_accumulator: f32,
    resize_to_video: bool,
    /// The settings-driven mpv options last applied, so a change only
    /// touches what changed (re-setting `hwdec` restarts decoding).
    applied_options: Vec<(&'static str, String)>,
    _settings_changed: Subscription,
    _pump: Option<Task<()>>,
}

impl PlayerView {
    pub fn new(initial_paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);

        let (wake_tx, mut wake_rx) = mpsc::unbounded::<Wake>();
        let frame_tx = wake_tx.clone();
        let settings = cx.global::<Settings>().clone();
        let applied_options = settings.mpv_options();
        let config = PlayerConfig {
            watch_later_dir: storage::watch_later_dir(),
            options: applied_options.clone(),
            volume: f64::from(settings.default_volume),
        };
        let settings_changed = cx.observe_global::<Settings>(Self::on_settings_changed);
        // On Windows mpv draws straight into a child window; elsewhere, or if
        // that window can't be made, frames come through the software renderer.
        #[cfg(windows)]
        let video_host = crate::video_host::VideoHost::new(&*window)
            .inspect_err(|err| eprintln!("inari: no native video window: {err:#}"))
            .ok();
        #[cfg(windows)]
        let embedded = video_host.as_ref().map(|host| host.wid());
        #[cfg(not(windows))]
        let embedded: Option<i64> = None;
        let target = match embedded {
            Some(wid) => VideoTarget::Window(wid),
            None => VideoTarget::Frames(Box::new(move || {
                let _ = frame_tx.unbounded_send(Wake::Frame);
            })),
        };
        let player = Player::new(
            &config,
            move || {
                let _ = wake_tx.unbounded_send(Wake::Events);
            },
            target,
        );
        let (player, startup_error) = match player {
            Ok(player) => (Some(player), None),
            Err(err) => (None, Some(SharedString::from(format!("{err:#}")))),
        };

        // Drain wakeups on the UI thread, coalescing bursts into one update.
        let pump = player.is_some().then(|| {
            cx.spawn_in(window, async move |this, cx| {
                while let Some(first) = wake_rx.next().await {
                    let (mut events, mut frame) = (false, false);
                    let mut note = |wake: Wake| match wake {
                        Wake::Events => events = true,
                        Wake::Frame => frame = true,
                    };
                    note(first);
                    while let Ok(wake) = wake_rx.try_recv() {
                        note(wake);
                    }
                    let updated = this.update_in(cx, |this, window, cx| {
                        this.on_wake(events, frame, window, cx);
                    });
                    if updated.is_err() {
                        break;
                    }
                    // With mpv drawing the video itself, the only steady stream
                    // of wakeups is the position ticking every frame; redrawing
                    // the UI for each one is wasted work, so take them in batches.
                    if embedded.is_some() {
                        cx.background_executor().timer(EVENT_BATCH).await;
                    }
                }
            })
        });

        let mut view = Self {
            player,
            #[cfg(windows)]
            video_host,
            video_ready_at: None,
            opening: false,
            opening_task: None,
            empty_since: None,
            empty_bounds: None,
            focus,
            startup_error,
            frame: None,
            retired: Vec::new(),
            controls_visible: true,
            last_activity: Instant::now(),
            hide_task: None,
            hovering_controls: false,
            hovering_volume: false,
            volume_open: false,
            volume_generation: 0,
            volume_changed: None,
            pointer_inside: true,
            controls_was_shown: true,
            controls_generation: 0,
            controls_faded_out: false,
            controls_fade_task: None,
            controls_fade: CONTROLS_FADE,
            drag: None,
            seek_preview: None,
            seek_hover: None,
            seek_bounds: Rc::default(),
            volume_bounds: Rc::default(),
            panel_speed_bounds: Rc::default(),
            show_remaining: settings.show_remaining_time,
            panel: Panel::None,
            settings_page: SettingsPage::Main,
            prefs_category: prefs::Category::General,
            prefs_opened: 0,
            menu_opened: 0,
            update_status: crate::update::UpdateStatus::Idle,
            update_task: None,
            download_started: None,
            download_fill: Cell::new((0.0, Instant::now())),
            remember_login: None,
            failure: None,
            reconnect: failure::Reconnect::default(),
            osd: None,
            osd_phase: OsdPhase::Entering,
            osd_generation: 0,
            play_flash: None,
            play_flash_generation: 0,
            play_flash_task: None,
            hold: None,
            hold_epoch: 0,
            hold_ended_at: None,
            osd_task: None,
            recent: if settings.remember_recent { storage::load_recent() } else { Vec::new() },
            open_dialog: None,
            tv: None,
            playlist_task: None,
            scroll_accumulator: 0.0,
            resize_to_video: false,
            applied_options,
            _settings_changed: settings_changed,
            _pump: pump,
        };
        if !initial_paths.is_empty() {
            view.open_paths(initial_paths, false, cx);
        }
        view
    }

    /// Saves the resume position and shuts mpv down. Called when the window
    /// closes, so it happens before the process exits.
    pub fn shutdown(&mut self) {
        if let Some(player) = self.player.take() {
            player.save_position();
        }
    }

    fn on_wake(&mut self, events: bool, frame: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_mut() else { return };
        let new_frame = if frame { player.video().and_then(|v| v.take_frame()) } else { None };
        let notices = if events { player.process_events() } else { Vec::new() };
        if let Some(frame) = new_frame {
            self.set_frame(frame);
        }
        for notice in notices {
            self.on_notice(notice, window, cx);
        }
        let ready = self.state().is_some_and(|s| s.video_ready);
        if ready != self.video_ready_at.is_some() {
            self.video_ready_at = ready.then(Instant::now);
        }
        cx.notify();
    }

    fn set_frame(&mut self, frame: Frame) {
        let Some(buffer) = image::RgbaImage::from_raw(frame.width, frame.height, frame.pixels)
        else {
            return;
        };
        // GPUI reads RenderImage pixels as BGRA, which is what the video
        // thread produced; the RgbaImage type is only a container here.
        let image = Arc::new(RenderImage::new(smallvec![image::Frame::new(buffer)]));
        if let Some(old) = self.frame.replace(image) {
            self.retired.push(old);
        }
    }

    /// Notes the window's size while the player is empty (see `empty_bounds`).
    fn track_empty_size(&mut self, empty: bool, window: &Window) {
        if !empty {
            self.empty_since = None;
            return;
        }
        if window.is_fullscreen() {
            return;
        }
        let shape = |b: gpui::WindowBounds| {
            (b.get_bounds().size, matches!(b, gpui::WindowBounds::Maximized(_)))
        };
        let bounds = window.window_bounds();
        match self.empty_since {
            None => self.empty_since = Some(bounds),
            // Moving the window isn't resizing it.
            Some(since) if shape(since) != shape(bounds) => self.empty_bounds = Some(bounds),
            Some(_) => {}
        }
    }

    fn finish_opening(&mut self, cx: &mut Context<Self>) {
        if self.opening {
            self.opening = false;
            self.opening_task = None;
            cx.notify();
        }
    }

    fn on_notice(&mut self, notice: Notice, window: &mut Window, cx: &mut Context<Self>) {
        match notice {
            Notice::StartFile => {
                self.reconnect.starting();
                if let Some(old) = self.frame.take() {
                    self.retired.push(old);
                }
                // TV fits the window to the first channel only: switching
                // channels shouldn't resize it each time.
                self.resize_to_video = !self.tv_window_fitted();
            }
            Notice::FileLoaded => {
                self.finish_opening(cx);
                self.playback_recovered();
                // While TV plays, the playlist is what's worth reopening.
                let path = self
                    .tv_source()
                    .map(str::to_owned)
                    .or_else(|| self.state().and_then(|s| s.path.clone()));
                if let Some(path) = path {
                    let streamed = is_url(&path);
                    let path = PathBuf::from(path);
                    if (streamed || path.exists()) && cx.global::<Settings>().remember_recent {
                        storage::push_recent(&mut self.recent, &path);
                    }
                }
                self.show_controls(cx);
            }
            Notice::VideoSizeChanged => {
                if self.resize_to_video {
                    self.resize_to_video = false;
                    self.note_tv_window_fitted();
                    if cx.global::<Settings>().fit_window_to_video {
                        self.fit_window_to_video(window, cx);
                    }
                }
            }
            Notice::PlaybackError(error) => self.playback_failed(Some(error), cx),
            Notice::StreamEnded => self.playback_failed(None, cx),
            Notice::Shutdown => cx.quit(),
        }
        let title =
            self.state().and_then(|s| s.media_title.clone()).unwrap_or_else(|| "Inari".to_owned());
        window.set_window_title(&title);
    }

    /// Back to how Inari opens: nothing playing, no panel, the window titled
    /// "Inari" at the size it has when empty, and the welcome screen.
    fn reset_to_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(player) = self.player.as_mut() {
            player.stop();
        }
        self.tv = None;
        self.playlist_task = None;
        self.clear_failure();
        self.finish_opening(cx);
        self.resize_to_video = false;
        self.panel = Panel::None;
        self.seek_preview = None;
        self.osd = None;
        self.osd_task = None;
        if let Some(old) = self.frame.take() {
            self.retired.push(old);
        }
        window.set_window_title("Inari");
        // The empty window's size: as it was left this session, else as
        // Inari last closed, else the first-launch default.
        let maximized = window.is_maximized();
        if !window.is_fullscreen() && !maximized {
            let empty = self
                .empty_bounds
                .map(|b| b.get_bounds().size)
                .or_else(|| storage::load_window_size().map(|s| size(px(s.width), px(s.height))));
            let empty = empty.unwrap_or(size(px(960.), px(540.)));
            window.resize(size(
                empty.width.max(px(MIN_WINDOW_WIDTH)),
                empty.height.max(px(MIN_WINDOW_HEIGHT)),
            ));
        }
        window.focus(&self.focus);
        cx.notify();
    }

    /// Resizes the window to the video's aspect ratio, as IINA does, keeping
    /// it within 85% of the screen.
    fn fit_window_to_video(&self, window: &mut Window, cx: &App) {
        let Some((vw, vh)) = self.state().and_then(|s| s.video_size) else { return };
        if window.is_fullscreen() {
            return;
        }
        // GPUI can resize but not move windows, so also stay within the room
        // between the window's current origin and the screen's far edges.
        let origin = window.bounds().origin;
        let (max_w, max_h) = window.display(cx).map_or((1600.0, 900.0), |display| {
            let screen = display.bounds();
            let room_w = (screen.right() - origin.x) / px(1.) - 16.0;
            let room_h = (screen.bottom() - origin.y) / px(1.) - 56.0;
            (
                (screen.size.width / px(1.) * 0.85).min(room_w),
                (screen.size.height / px(1.) * 0.85).min(room_h),
            )
        });
        // Video pixels map 1:1 to physical pixels, like mpv's default window.
        let scale = window.scale_factor();
        let (w, h) = fit_window_size((vw as f32 / scale, vh as f32 / scale), (max_w, max_h));
        window.resize(size(px(w), px(h)));
    }

    fn state(&self) -> Option<&crate::player::PlayerState> {
        self.player.as_ref().map(|p| &p.state)
    }

    // ----- controls visibility -------------------------------------------

    fn controls_shown(&self) -> bool {
        let Some(state) = self.state() else { return true };
        if self.drag.is_some() || self.panel != Panel::None {
            return true;
        }
        // Like IINA, the dock gets out of the way as soon as the pointer
        // leaves the window, even while paused.
        if !self.pointer_inside {
            return state.idle;
        }
        self.controls_visible
            || state.paused
            || state.idle
            || self.hovering_controls
            || self.drag.is_some()
            || self.panel != Panel::None
    }

    fn show_controls(&mut self, cx: &mut Context<Self>) {
        self.last_activity = Instant::now();
        if !self.controls_visible {
            self.controls_visible = true;
            cx.notify();
        }
        if self.hide_task.is_none() {
            self.schedule_hide(hide_controls_after(cx), cx);
        }
    }

    fn schedule_hide(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                this.hide_task = None;
                let idle_for = this.last_activity.elapsed();
                let hide_after = hide_controls_after(cx);
                if idle_for < hide_after {
                    this.schedule_hide(hide_after - idle_for, cx);
                } else {
                    this.controls_visible = false;
                    // The dock goes away under the pointer without a hover-out.
                    this.hovering_volume = false;
                    cx.notify();
                }
            });
        }));
    }

    // ----- opening files ---------------------------------------------------

    fn open_paths(&mut self, paths: Vec<PathBuf>, append: bool, cx: &mut Context<Self>) {
        let (subtitles, media): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| is_subtitle(p));
        // A single playlist may be a list of TV channels: read it first.
        if let [playlist] = media.as_slice()
            && !append
            && (crate::iptv::is_playlist(&playlist.to_string_lossy())
                || crate::xtream::Account::from_url(&playlist.to_string_lossy()).is_some())
        {
            self.load_playlist(playlist.clone(), cx);
            return;
        }
        let Some(player) = self.player.as_mut() else { return };
        if !media.is_empty() {
            if !append {
                self.tv = None;
                self.failure = None;
                self.reconnect = failure::Reconnect::default();
            }
            let idle = player.state.idle;
            player.open(&media, append);
            if idle {
                self.begin_opening(cx);
            }
        }
        let Some(player) = self.player.as_mut() else { return };
        // Dropping a subtitle file onto a playing video loads it, like IINA.
        if !player.state.idle {
            for sub in &subtitles {
                player.add_subtitle(sub);
            }
        }
        self.show_controls(cx);
        cx.notify();
    }

    /// Keeps the window dark while the first file loads, rather than
    /// flashing the welcome screen.
    fn begin_opening(&mut self, cx: &mut Context<Self>) {
        self.opening = true;
        // In case mpv never reports back, don't stay dark forever.
        self.opening_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPENING_TIMEOUT).await;
            let _ = this.update(cx, |this, cx| this.finish_opening(cx));
        }));
    }

    fn prompt_open(&mut self, append: bool, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = this.update(cx, |this, cx| this.open_paths(paths, append, cx));
            }
        })
        .detach();
    }

    /// Ctrl+V over the player opens a link or a file path on the clipboard.
    fn paste_url(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
        let text = text.trim().trim_matches('"');
        if is_url(text) || std::path::Path::new(text).is_file() {
            self.open_paths(vec![PathBuf::from(text)], false, cx);
        }
    }

    fn prompt_subtitle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Load Subtitle".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let _ = this.update(cx, |this, cx| {
                    if let (Some(player), Some(path)) = (this.player.as_ref(), paths.first()) {
                        player.add_subtitle(path);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ----- dragging sliders ------------------------------------------------

    fn fraction_in(bounds: &Rc<Cell<Bounds<Pixels>>>, position: Point<Pixels>) -> f32 {
        let bounds = bounds.get();
        if bounds.size.width <= px(0.) {
            return 0.0;
        }
        ((position.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0)
    }

    fn start_drag(&mut self, drag: Drag, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag = Some(drag);
        self.drag_to(position, cx);
    }

    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        let Some(player) = self.player.as_mut() else { return };
        match drag {
            Drag::Seek => {
                let fraction = Self::fraction_in(&self.seek_bounds, position);
                if self.seek_preview != Some(fraction) {
                    self.seek_preview = Some(fraction);
                    player.seek_fraction(fraction, false);
                }
            }
            Drag::Volume => {
                let fraction = Self::fraction_in(&self.volume_bounds, position);
                player.set_volume(f64::from(fraction) * 100.0);
            }
            Drag::PanelSpeed => {
                use crate::player::{SPEED_SLIDER_MAX, SPEED_SLIDER_MIN};
                let fraction = f64::from(Self::fraction_in(&self.panel_speed_bounds, position));
                let speed = SPEED_SLIDER_MIN + fraction * (SPEED_SLIDER_MAX - SPEED_SLIDER_MIN);
                player.set_speed((speed * 20.0).round() / 20.0);
            }
        }
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take() == Some(Drag::Seek)
            && let (Some(player), Some(fraction)) = (self.player.as_mut(), self.seek_preview)
        {
            player.seek_fraction(fraction, true);
        }
        self.seek_preview = None;
        cx.notify();
    }

    // ----- actions ---------------------------------------------------------

    fn with_player(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Player) -> Option<Osd>) {
        let Some(player) = self.player.as_mut() else { return };
        if let Some(message) = f(player) {
            self.show_osd(message, cx);
        }
        cx.notify();
    }

    fn toggle_pause(&mut self, _: &TogglePause, _: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.as_ref() else { return };
        if player.state.idle {
            return;
        }
        // The symbol for what just happened: pause when pausing.
        let glyph = if player.state.paused { Icon::Play } else { Icon::Pause };
        self.with_player(cx, |p| {
            p.toggle_pause();
            None
        });
        self.flash_play_state(glyph, cx);
    }

    /// Plays or pauses from the on-screen button, which already shows what
    /// it does, so without the flash the shortcut gets.
    fn toggle_pause_quietly(&mut self, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.toggle_pause();
            None
        });
    }

    fn seek_by(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.seek_relative(seconds);
            let (icon, sign) =
                if seconds < 0.0 { (Icon::Rewind, "−") } else { (Icon::Forward, "+") };
            let target = p.state.position.map(|pos| {
                // min/max rather than clamp: a live stream's length can be
                // missing or odd, and clamp panics on a bad range.
                let end = p.state.duration.unwrap_or(f64::MAX);
                (pos + seconds).min(end).max(0.0)
            });
            let mut osd = Osd::new(icon, format!("{sign}{} seconds", seconds.abs()));
            if let (Some(target), Some(duration)) = (target, p.state.duration)
                && !p.state.is_live()
            {
                osd = osd.value(format!("{} / {}", format_time(target), format_time(duration)));
            }
            Some(osd)
        });
    }

    /// Seeks by the seek-step setting, `direction` times (negative is back).
    fn seek_step(&mut self, direction: f64, cx: &mut Context<Self>) {
        let step = f64::from(cx.global::<Settings>().seek_step);
        self.seek_by(direction * step, cx);
    }

    fn on_settings_changed(&mut self, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().clone();
        let options = settings.mpv_options();
        let changed: Vec<_> =
            options.iter().filter(|o| !self.applied_options.contains(o)).cloned().collect();
        if let Some(player) = self.player.as_mut()
            && !changed.is_empty()
        {
            player.apply_options(&changed);
        }
        self.applied_options = options;
        self.show_remaining = settings.show_remaining_time;
        // Also picks up "Clear" in the Settings pane, which empties the file.
        self.recent = if settings.remember_recent { storage::load_recent() } else { Vec::new() };
        cx.notify();
    }

    fn change_volume(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.set_volume(snap_volume(p.state.volume + delta));
            Some(Osd::volume(p.state.volume, p.state.muted))
        });
    }

    fn toggle_mute(&mut self, _: &ToggleMute, _: &mut Window, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.set_muted(!p.state.muted);
            Some(Osd::volume(p.state.volume, p.state.muted))
        });
    }

    fn toggle_fullscreen(
        &mut self,
        _: &ToggleFullscreen,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.toggle_fullscreen();
    }

    fn exit_fullscreen(&mut self, _: &ExitFullscreen, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::None {
            self.panel = Panel::None;
            cx.notify();
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    fn speed_message(p: &Player) -> Option<Osd> {
        Some(Osd::new(Icon::Speed, "Speed").value(format!("{}×", format_speed(p.state.speed))))
    }

    fn step_speed(&mut self, faster: bool, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.step_speed(faster);
            Self::speed_message(p)
        });
    }

    fn set_speed(&mut self, speed: f64, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.set_speed(speed);
            Self::speed_message(p)
        });
    }

    fn nudge_speed(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.nudge_speed(delta);
            Self::speed_message(p)
        });
    }

    fn toggle_loop(&mut self, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.toggle_loop();
            Some(Osd::new(Icon::Repeat, "Loop").value(on_off(p.state.looping)))
        });
    }

    fn toggle_flip(&mut self, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.toggle_flip();
            Some(Osd::new(Icon::Flip, "Flip horizontally").value(on_off(p.state.flipped)))
        });
    }

    fn cycle_track(&mut self, kind: TrackKind, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.cycle_track(kind);
            None
        });
        // The new selection arrives with the next track-list update.
        let (icon, label) = if kind == TrackKind::Audio {
            (Icon::Headphones, "Audio track")
        } else {
            (Icon::Subtitles, "Subtitles")
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let _ = this.update(cx, |this, cx| {
                let name = this
                    .state()
                    .and_then(|s| s.tracks_of(kind).find(|t| t.selected).map(|t| t.label()))
                    .unwrap_or_else(|| "Off".to_owned());
                this.show_osd(Osd::new(icon, label).value(name), cx);
            });
        })
        .detach();
    }

    fn sub_delay(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.adjust_sub_delay(delta);
            Some(Osd::new(Icon::Subtitles, "Subtitle delay").value(format_delay(p.state.sub_delay)))
        });
    }

    fn audio_delay(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.with_player(cx, |p| {
            p.adjust_audio_delay(delta);
            Some(Osd::new(Icon::Headphones, "Audio delay").value(format_delay(p.state.audio_delay)))
        });
    }

    /// Opens the settings menu on one of its pages, or closes it if it's
    /// already showing that page.
    fn toggle_settings_page(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        if self.panel == Panel::Tracks && self.settings_page == page {
            self.panel = Panel::None;
        } else {
            if self.panel != Panel::Tracks {
                self.menu_opened += 1;
            }
            self.panel = Panel::Tracks;
            self.settings_page = page;
        }
        cx.notify();
    }

    fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = if self.panel == panel { Panel::None } else { panel };
        // The settings menu always opens on its main page.
        self.settings_page = SettingsPage::Main;
        if self.panel == Panel::Preferences {
            self.prefs_opened += 1;
        } else if self.panel == Panel::Tracks {
            self.menu_opened += 1;
        }
        cx.notify();
    }

    fn register_actions(
        div: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use gpui::InteractiveElement as _;
        div.on_action(cx.listener(Self::toggle_pause))
            .on_action(cx.listener(|this, _: &SeekForward, _, cx| this.seek_step(1.0, cx)))
            .on_action(cx.listener(|this, _: &SeekBackward, _, cx| this.seek_step(-1.0, cx)))
            .on_action(cx.listener(|this, _: &SeekForwardLong, _, cx| this.seek_by(30.0, cx)))
            .on_action(cx.listener(|this, _: &SeekBackwardLong, _, cx| this.seek_by(-30.0, cx)))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| this.change_volume(5.0, cx)))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| this.change_volume(-5.0, cx)))
            .on_action(cx.listener(Self::toggle_mute))
            .on_action(cx.listener(Self::toggle_fullscreen))
            .on_action(cx.listener(Self::exit_fullscreen))
            .on_action(cx.listener(|this, _: &SpeedUp, _, cx| this.step_speed(true, cx)))
            .on_action(cx.listener(|this, _: &SpeedDown, _, cx| this.step_speed(false, cx)))
            .on_action(cx.listener(|this, _: &SpeedReset, _, cx| this.set_speed(1.0, cx)))
            .on_action(
                cx.listener(|this, _: &OpenFile, window, cx| this.prompt_open(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenUrl, window, cx| this.open_url_dialog(window, cx)),
            )
            .on_action(cx.listener(|this, _: &PasteUrl, _, cx| this.paste_url(cx)))
            .on_action(
                cx.listener(|this, _: &ToggleGuide, window, cx| this.toggle_guide(window, cx)),
            )
            .on_action(cx.listener(|this, _: &PreviousChannel, _, cx| this.previous_channel(cx)))
            .on_action(cx.listener(|this, _: &ToggleFavourite, _, cx| this.favourite_current(cx)))
            .on_action(cx.listener(|this, _: &NextFile, _, cx| {
                if this.tv.is_some() {
                    return this.step_channel(1, cx);
                }
                this.with_player(cx, |p| {
                    p.playlist_next();
                    None
                });
            }))
            .on_action(cx.listener(|this, _: &PrevFile, _, cx| {
                if this.tv.is_some() {
                    return this.step_channel(-1, cx);
                }
                this.with_player(cx, |p| {
                    p.playlist_prev();
                    None
                });
            }))
            .on_action(cx.listener(|this, _: &CycleSubtitle, _, cx| {
                this.cycle_track(TrackKind::Subtitle, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CycleAudio, _, cx| this.cycle_track(TrackKind::Audio, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSubtitles, _, cx| {
                this.with_player(cx, |p| {
                    p.toggle_sub_visibility();
                    let value = if p.state.sub_visible { "Shown" } else { "Hidden" };
                    Some(Osd::new(Icon::Subtitles, "Subtitles").value(value))
                });
            }))
            .on_action(cx.listener(|this, _: &ToggleLoop, _, cx| this.toggle_loop(cx)))
            .on_action(cx.listener(|this, _: &ToggleFlip, _, cx| this.toggle_flip(cx)))
            .on_action(cx.listener(|this, _: &SubDelayMinus, _, cx| this.sub_delay(-0.1, cx)))
            .on_action(cx.listener(|this, _: &SubDelayPlus, _, cx| this.sub_delay(0.1, cx)))
            .on_action(cx.listener(|this, _: &FrameStep, _, cx| {
                this.with_player(cx, |p| {
                    p.frame_step(true);
                    None
                });
            }))
            .on_action(cx.listener(|this, _: &FrameBackStep, _, cx| {
                this.with_player(cx, |p| {
                    p.frame_step(false);
                    None
                });
            }))
            .on_action(
                cx.listener(|this, _: &TogglePlaylist, _, cx| {
                    this.toggle_panel(Panel::Playlist, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ToggleTracks, _, cx| this.toggle_panel(Panel::Tracks, cx)),
            )
            .on_action(cx.listener(|this, _: &Screenshot, _, cx| {
                this.with_player(cx, |p| {
                    p.screenshot();
                    Some(Osd::new(Icon::Camera, "Screenshot saved").value("Desktop"))
                });
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.toggle_panel(Panel::Preferences, cx)
            }))
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                this.shutdown();
                cx.quit();
            }))
    }
}

/// What the Open URL dialog's text opens: a link as it is, a file path that
/// exists, or a bare address ("example.com/live.m3u8") as https.
fn media_target(text: &str) -> Option<PathBuf> {
    let text = text.trim().trim_matches('"');
    if text.is_empty() {
        None
    } else if is_url(text) || std::path::Path::new(text).exists() {
        Some(PathBuf::from(text))
    } else if text.contains('.') && !text.contains(char::is_whitespace) {
        Some(PathBuf::from(format!("https://{text}")))
    } else {
        None
    }
}

fn is_subtitle(path: &std::path::Path) -> bool {
    const EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub", "sup", "idx", "smi"];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|s| s.eq_ignore_ascii_case(e)))
}

const MIN_WINDOW_WIDTH: f32 = 480.0;
const MIN_WINDOW_HEIGHT: f32 = 270.0;

/// Scales `video` (logical pixels) down to fit `max`, then up to the
/// minimum window width, keeping the aspect ratio.
fn fit_window_size(video: (f32, f32), max: (f32, f32)) -> (f32, f32) {
    let (w, h) = (video.0.max(1.0), video.1.max(1.0));
    let fit = (max.0 / w).min(max.1 / h).min(1.0);
    let (w, h) = (w * fit, h * fit);
    if w < MIN_WINDOW_WIDTH { (MIN_WINDOW_WIDTH, h * MIN_WINDOW_WIDTH / w) } else { (w, h) }
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

fn format_speed(speed: f64) -> String {
    let text = format!("{speed:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// "+0.25s", "−0.1s" or "0s".
fn format_delay(seconds: f64) -> String {
    let rounded = (seconds * 100.0).round() / 100.0;
    if rounded == 0.0 {
        return "0s".to_owned();
    }
    let sign = if rounded < 0.0 { "−" } else { "+" };
    let text = format!("{:.2}", rounded.abs());
    format!("{sign}{}s", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Rounds a volume to the nearest 5% so stepping always lands on round values.
fn snap_volume(volume: f64) -> f64 {
    ((volume / 5.0).round() * 5.0).clamp(0.0, crate::player::VOLUME_MAX)
}

/// Remembers the empty window's size for next time. In fullscreen or
/// maximized, that's the size it returns to, so restoring it later lands
/// somewhere sane.
fn save_window_size(bounds: gpui::WindowBounds) {
    use gpui::WindowBounds;

    let (bounds, maximized) = match bounds {
        WindowBounds::Windowed(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, false),
        WindowBounds::Maximized(bounds) => (bounds, true),
    };
    storage::save_window_size(storage::WindowSize {
        width: bounds.size.width / px(1.),
        height: bounds.size.height / px(1.),
        maximized,
    });
}

/// Opens the main window.
pub fn open_window(initial_paths: Vec<PathBuf>, cx: &mut App) -> anyhow::Result<()> {
    use gpui::{TitlebarOptions, WindowBounds, WindowOptions};

    // Open at the size Inari last closed at, if it still fits the screen.
    let remembered = storage::load_window_size();
    let (mut width, mut height) = remembered.map_or((960.0, 540.0), |s| (s.width, s.height));
    if let Some(display) = cx.primary_display() {
        let screen = display.bounds().size;
        width = width.min(screen.width / px(1.));
        height = height.min(screen.height / px(1.));
    }
    let bounds = Bounds::centered(
        None,
        size(px(width.max(MIN_WINDOW_WIDTH)), px(height.max(MIN_WINDOW_HEIGHT))),
        cx,
    );
    let window_bounds = if remembered.is_some_and(|s| s.maximized) {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    let window = cx.open_window(
        WindowOptions {
            window_bounds: Some(window_bounds),
            // Frameless: the video runs to the top edge, under our own title bar.
            titlebar: Some(TitlebarOptions {
                title: Some("Inari".into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
            // Lets mpv's video window show through where the UI doesn't paint.
            #[cfg(windows)]
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            app_id: Some("inari".into()),
            ..Default::default()
        },
        |window, cx| {
            let view = cx.new(|cx| PlayerView::new(initial_paths, window, cx));
            let closing = view.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                let _ = closing.update(cx, |view, _| {
                    if let Some(bounds) = view.empty_bounds {
                        save_window_size(bounds);
                    }
                    view.shutdown();
                });
                // Closing the player quits the app.
                cx.defer(|cx| cx.quit());
                true
            });
            view
        },
    )?;
    let _ = window;
    cx.on_window_closed(|cx| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_dialog_targets() {
        let target = |text| media_target(text).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(
            target(" https://a.example/x.m3u8 ").as_deref(),
            Some("https://a.example/x.m3u8")
        );
        assert_eq!(target("a.example/live.m3u8").as_deref(), Some("https://a.example/live.m3u8"));
        assert_eq!(target(""), None);
        assert_eq!(target("not a link"), None);
    }

    #[test]
    fn recognises_subtitles() {
        assert!(is_subtitle(std::path::Path::new("movie.en.SRT")));
        assert!(!is_subtitle(std::path::Path::new("movie.mkv")));
        assert!(!is_subtitle(std::path::Path::new("noext")));
    }

    #[test]
    fn window_fits_screen_and_keeps_aspect() {
        assert_eq!(fit_window_size((1920.0, 1080.0), (1632.0, 918.0)), (1632.0, 918.0));
        assert_eq!(fit_window_size((640.0, 360.0), (1632.0, 918.0)), (640.0, 360.0));
        let (w, h) = fit_window_size((320.0, 240.0), (1632.0, 918.0));
        assert_eq!((w, h), (480.0, 360.0));
    }

    #[test]
    fn formats_speed_without_trailing_zeros() {
        assert_eq!(format_speed(1.0), "1");
        assert_eq!(format_speed(1.25), "1.25");
        assert_eq!(format_speed(0.5), "0.5");
    }

    #[test]
    fn formats_delays_with_sign() {
        assert_eq!(format_delay(0.0), "0s");
        assert_eq!(format_delay(0.1), "+0.1s");
        assert_eq!(format_delay(-0.25), "−0.25s");
        assert_eq!(format_delay(1e-9), "0s");
    }

    #[test]
    fn volume_snaps_to_five_percent() {
        assert_eq!(snap_volume(83.0), 85.0);
        assert_eq!(snap_volume(82.0), 80.0);
        assert_eq!(snap_volume(-10.0), 0.0);
        assert_eq!(snap_volume(500.0), crate::player::VOLUME_MAX);
    }
}
