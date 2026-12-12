//! Player model: owns the mpv instance and the video output, and mirrors the
//! mpv properties the UI shows. Free of GPUI so it can be reasoned about and
//! tested on its own.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;

use crate::mpv::{Event, Format, Mpv, PropertyValue};
use crate::video::VideoOutput;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

impl TrackKind {
    fn from_mpv(kind: &str) -> Option<Self> {
        match kind {
            "video" => Some(Self::Video),
            "audio" => Some(Self::Audio),
            "sub" => Some(Self::Subtitle),
            _ => None,
        }
    }

    /// The mpv property that selects a track of this kind.
    fn property(self) -> &'static str {
        match self {
            Self::Video => "vid",
            Self::Audio => "aid",
            Self::Subtitle => "sid",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: i64,
    pub kind: TrackKind,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub channels: Option<i64>,
    pub sample_rate: Option<i64>,
    /// Clockwise rotation from the file's metadata (phone videos), in degrees.
    pub rotation: Option<i64>,
    pub selected: bool,
    pub default: bool,
    pub external: bool,
}

/// A chapter mark: where it starts and, if the file names it, its title.
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: Option<String>,
    /// Start time in seconds.
    pub time: f64,
}

impl Track {
    /// Human-readable name, e.g. "English · Commentary".
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if let Some(lang) = &self.lang {
            parts.push(language_name(lang).to_owned());
        }
        if let Some(title) = &self.title
            && parts.first().is_none_or(|lang| lang != title)
        {
            parts.push(title.clone());
        }
        if parts.is_empty() {
            parts.push(format!("Track {}", self.id));
        }
        parts.join(" · ")
    }

    /// Technical details, e.g. "AAC · 5.1 · 48 kHz".
    pub fn details(&self) -> String {
        let mut parts = Vec::new();
        if let Some(codec) = &self.codec {
            parts.push(codec_name(codec));
        }
        if let Some(channels) = self.channels {
            parts.push(channel_layout(channels));
        }
        if let Some(rate) = self.sample_rate.filter(|r| *r > 0) {
            let khz = rate as f64 / 1000.0;
            parts.push(if khz.fract() == 0.0 {
                format!("{khz:.0} kHz")
            } else {
                format!("{khz} kHz")
            });
        }
        if self.external {
            parts.push("External".to_owned());
        }
        parts.join(" · ")
    }
}

fn codec_name(codec: &str) -> String {
    match codec {
        "subrip" => "SRT".to_owned(),
        "ass" | "ssa" => "ASS".to_owned(),
        "hdmv_pgs_subtitle" => "PGS".to_owned(),
        "dvd_subtitle" => "VobSub".to_owned(),
        "webvtt" => "WebVTT".to_owned(),
        "eac3" => "E-AC-3".to_owned(),
        "truehd" => "TrueHD".to_owned(),
        "opus" => "Opus".to_owned(),
        "vorbis" => "Vorbis".to_owned(),
        other => other.to_uppercase(),
    }
}

fn channel_layout(channels: i64) -> String {
    match channels {
        1 => "Mono".to_owned(),
        2 => "Stereo".to_owned(),
        6 => "5.1".to_owned(),
        8 => "7.1".to_owned(),
        n => format!("{n} ch"),
    }
}

/// Maps common ISO 639 codes to English names; unknown codes pass through.
fn language_name(code: &str) -> &str {
    match code {
        "en" | "eng" => "English",
        "ja" | "jpn" => "Japanese",
        "fr" | "fre" | "fra" => "French",
        "de" | "ger" | "deu" => "German",
        "es" | "spa" => "Spanish",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "ru" | "rus" => "Russian",
        "zh" | "chi" | "zho" => "Chinese",
        "ko" | "kor" => "Korean",
        "nl" | "dut" | "nld" => "Dutch",
        "sv" | "swe" => "Swedish",
        "pl" | "pol" => "Polish",
        "ar" | "ara" => "Arabic",
        "hi" | "hin" => "Hindi",
        _ => code,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistEntry {
    pub filename: String,
    pub title: Option<String>,
    pub current: bool,
}

impl PlaylistEntry {
    pub fn display_name(&self) -> String {
        self.title.clone().unwrap_or_else(|| {
            Path::new(&self.filename)
                .file_name()
                .map_or_else(|| self.filename.clone(), |n| n.to_string_lossy().into_owned())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerState {
    pub media_title: Option<String>,
    pub path: Option<String>,
    pub duration: Option<f64>,
    pub position: Option<f64>,
    pub paused: bool,
    pub idle: bool,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub sub_delay: f64,
    pub sub_scale: f64,
    pub audio_delay: f64,
    pub sub_visible: bool,
    /// Repeat the current file (mpv's loop-file).
    pub looping: bool,
    /// Video mirrored left to right.
    pub flipped: bool,
    pub video_size: Option<(u32, u32)>,
    /// mpv's video output is up, so pictures are reaching the screen.
    pub video_ready: bool,
    pub tracks: Vec<Track>,
    /// In order of start time.
    pub chapters: Vec<Chapter>,
    pub playlist: Vec<PlaylistEntry>,
    pub playlist_pos: Option<usize>,
    /// What of a stream is buffered and can be sought within, as (start,
    /// end) in stream time.
    pub seekable: Option<(f64, f64)>,
    /// The length keeps growing, as a live HLS stream's does while its
    /// playlist is refreshed.
    pub growing: bool,
    /// How far the live edge runs ahead of playback, measured when the
    /// viewer left it (by seeking back or pausing). None while watching live.
    pub live_lag: Option<f64>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            media_title: None,
            path: None,
            duration: None,
            position: None,
            paused: false,
            idle: true,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            sub_delay: 0.0,
            sub_scale: 1.0,
            audio_delay: 0.0,
            sub_visible: true,
            looping: false,
            flipped: false,
            video_size: None,
            video_ready: false,
            tracks: Vec::new(),
            chapters: Vec::new(),
            playlist: Vec::new(),
            playlist_pos: None,
            seekable: None,
            growing: false,
            live_lag: None,
        }
    }
}

impl PlayerState {
    pub fn tracks_of(&self, kind: TrackKind) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.kind == kind)
    }

    pub fn has_video(&self) -> bool {
        self.video_size.is_some()
    }

    /// The chapter playing at `time` seconds, if the file has chapters.
    pub fn chapter_at(&self, time: f64) -> Option<&Chapter> {
        chapter_index(&self.chapters, time).and_then(|i| self.chapters.get(i))
    }

    pub fn progress(&self) -> f32 {
        if self.is_live() {
            return match (self.live_window(), self.position) {
                (Some((start, edge)), Some(pos)) if self.live_lag.is_some() => {
                    ((pos - start) / (edge - start)).clamp(0.0, 1.0) as f32
                }
                // Watching live: at the edge.
                _ => 1.0,
            };
        }
        match (self.position, self.duration) {
            (Some(pos), Some(dur)) if dur > 0.0 => (pos / dur).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }

    /// The stretch of a live stream that can be gone back over, as (start,
    /// live edge) in stream time, once it's long enough to be worth showing.
    /// The edge is where playback sits when watching live, a little behind
    /// the newest data mpv has fetched.
    pub fn live_window(&self) -> Option<(f64, f64)> {
        if !self.is_live() {
            return None;
        }
        let (start, end) = self.seekable?;
        let lag = match self.live_lag {
            Some(lag) => lag,
            None => (end - self.position?).max(0.0),
        };
        let edge = (end - lag).max(start);
        (edge - start >= LIVE_WINDOW_MIN).then_some((start, edge))
    }

    /// How far behind live playback is, in seconds: 0 when watching live.
    pub fn behind_live(&self) -> f64 {
        match (self.live_lag, self.seekable, self.position) {
            (Some(lag), Some((_, end)), Some(pos)) => (end - pos - lag).max(0.0),
            _ => 0.0,
        }
    }

    /// Playing a live stream: one with no length, or one whose length keeps
    /// growing. A file's length is known by the time it starts playing.
    pub fn is_live(&self) -> bool {
        !self.idle
            && self.position.is_some()
            && (self.growing || self.duration.is_none_or(|d| d <= 0.0))
    }
}

/// Something the UI should react to beyond re-rendering.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    FileLoaded,
    StartFile,
    VideoSizeChanged,
    PlaybackError(String),
    /// A live stream or channel came to an end: it dropped.
    StreamEnded,
    Shutdown,
}

#[derive(Clone, Copy)]
enum Prop {
    TimePos,
    Duration,
    Pause,
    Volume,
    Mute,
    Speed,
    MediaTitle,
    Path,
    IdleActive,
    TrackList,
    ChapterList,
    Playlist,
    PlaylistPos,
    Width,
    Height,
    SubDelay,
    SubScale,
    AudioDelay,
    SubVisibility,
    VoConfigured,
    CacheState,
    EofReached,
}

const OBSERVED: &[(Prop, &str, Format)] = &[
    (Prop::TimePos, "time-pos", Format::Double),
    (Prop::Duration, "duration", Format::Double),
    (Prop::Pause, "pause", Format::Flag),
    (Prop::Volume, "volume", Format::Double),
    (Prop::Mute, "mute", Format::Flag),
    (Prop::Speed, "speed", Format::Double),
    (Prop::MediaTitle, "media-title", Format::String),
    (Prop::Path, "path", Format::String),
    (Prop::IdleActive, "idle-active", Format::Flag),
    (Prop::TrackList, "track-list", Format::None),
    (Prop::ChapterList, "chapter-list", Format::None),
    (Prop::Playlist, "playlist", Format::None),
    (Prop::PlaylistPos, "playlist-pos", Format::Int),
    (Prop::Width, "dwidth", Format::Int),
    (Prop::Height, "dheight", Format::Int),
    (Prop::SubDelay, "sub-delay", Format::Double),
    (Prop::SubScale, "sub-scale", Format::Double),
    (Prop::AudioDelay, "audio-delay", Format::Double),
    (Prop::SubVisibility, "sub-visibility", Format::Flag),
    (Prop::VoConfigured, "vo-configured", Format::Flag),
    (Prop::CacheState, "demuxer-cache-state", Format::None),
    (Prop::EofReached, "eof-reached", Format::Flag),
];

/// A live stream's seek bar appears once this much can be gone back over.
const LIVE_WINDOW_MIN: f64 = 10.0;
/// Within this of the live edge counts as live.
pub const LIVE_SLACK: f64 = 2.0;

pub const VOLUME_MAX: f64 = 130.0;
pub const SPEED_STEPS: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0];
/// Range of the speed slider; presets and keys can go faster (up to 4×).
pub const SPEED_SLIDER_MIN: f64 = 0.25;
pub const SPEED_SLIDER_MAX: f64 = 2.0;

pub struct Player {
    // Field order matters: the video thread holds a render context that must
    // be freed before the mpv handle is destroyed.
    video: Option<VideoOutput>,
    mpv: Arc<Mpv>,
    pub state: PlayerState,
    has_file: bool,
    sub_margin: Option<f64>,
    /// Rotation the `@inari-rotate` filter currently applies, in degrees.
    rotation: i64,
    /// mpv draws into a native window rather than handing frames over.
    embedded: bool,
    /// Playing an IPTV channel: live, so nothing resumes or is resumed.
    channel: bool,
    /// The settings' resume options, held back while a channel plays.
    resume_options: Vec<(&'static str, String)>,
    /// How many times the length has grown while playing.
    duration_growth: u8,
    /// What was last opened in place of everything else, to open again.
    source: Option<String>,
}

/// The options that make files resume where they were left.
const RESUME_OPTIONS: [&str; 2] = ["save-position-on-quit", "resume-playback"];

/// mpv's default `sub-margin-y`.
pub const DEFAULT_SUB_MARGIN: f64 = 34.0;

/// The `sub-margin-y` that keeps subtitles clear of an overlay covering the
/// bottom `covered` logical pixels of a `viewport`, for video of `video_aspect`
/// (width / height) letterboxed into it.
pub fn sub_margin_for_overlay(viewport: (f32, f32), video_aspect: f32, covered: f32) -> f64 {
    let (vw, vh) = viewport;
    if vw <= 0.0 || vh <= 0.0 || video_aspect <= 0.0 {
        return DEFAULT_SUB_MARGIN;
    }
    let shown_height = vh.min(vw / video_aspect);
    let video_bottom = (vh + shown_height) / 2.0;
    let overlap = (video_bottom - (vh - covered)).max(0.0);
    // mpv scales subtitle metrics as if the video were 720 lines tall.
    DEFAULT_SUB_MARGIN + f64::from(overlap / shown_height * 720.0)
}

/// Where mpv draws the picture.
pub enum VideoTarget {
    /// mpv's own GPU output (`vo=gpu-next`) inside the native window with
    /// this handle, which sits under the transparent UI.
    Window(i64),
    /// Software-rendered frames handed to the UI; the callback fires (from
    /// the video thread) whenever one is ready.
    Frames(Box<dyn Fn() + Send>),
}

pub struct PlayerConfig {
    pub watch_later_dir: Option<PathBuf>,
    /// Options from the user's settings (see `Settings::mpv_options`).
    pub options: Vec<(&'static str, String)>,
    /// Volume to start at, in percent.
    pub volume: f64,
}

impl Player {
    /// `on_wakeup` runs on mpv's threads when events are pending; `on_frame`
    /// runs on the video thread when a frame is ready. Both should only
    /// schedule work on the UI thread.
    pub fn new(
        config: &PlayerConfig,
        on_wakeup: impl Fn() + Send + Sync + 'static,
        target: VideoTarget,
    ) -> Result<Self> {
        let watch_later =
            config.watch_later_dir.as_ref().map(|dir| dir.to_string_lossy().into_owned());
        let mut options: Vec<(&str, &str)> = vec![
            // Don't read the user's mpv config or key bindings; Inari owns the UI.
            ("config", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("idle", "yes"),
            // Stay on the last frame when a file ends, like IINA.
            ("keep-open", "yes"),
            ("volume-max", "130"),
            // Resume position and track choices only, not volume or speed.
            ("watch-later-options", "start,aid,sid"),
            ("ytdl", "no"),
            ("terminal", "no"),
            ("screenshot-directory", "~~desktop/"),
            // Keep a few minutes of a live stream to go back over (mpv's
            // default is 50 MiB).
            ("demuxer-max-back-bytes", "256MiB"),
            // Join a live HLS stream at its newest segment, not three back
            // (FFmpeg's default), so a channel starts at live.
            ("demuxer-lavf-o", "live_start_index=-1"),
        ];
        let embedded = matches!(target, VideoTarget::Window(_));
        let wid = match &target {
            VideoTarget::Window(wid) => wid.to_string(),
            VideoTarget::Frames(_) => String::new(),
        };
        if embedded {
            options.extend([
                ("wid", wid.as_str()),
                ("vo", "gpu-next"),
                // The UI draws its own pointer over the video.
                ("input-cursor", "no"),
                ("cursor-autohide", "no"),
            ]);
        } else {
            // Frames go through the render API rather than an mpv window.
            options.push(("vo", "libmpv"));
            // The software renderer ignores rotation metadata, so Inari
            // rotates with a filter instead (see `apply_rotation`). mpv's
            // GPU output rotates by itself.
            options.push(("video-rotate", "no"));
        }
        if let Some(dir) = &watch_later {
            options.push(("watch-later-directory", dir));
        }
        let volume = config.volume.clamp(0.0, VOLUME_MAX).to_string();
        options.push(("volume", &volume));
        options.extend(
            config
                .options
                .iter()
                .map(|(name, value)| (*name, output_option(embedded, name, value))),
        );
        let mpv = Arc::new(Mpv::new(&options)?);
        mpv.request_log_messages("warn")?;
        for (index, (_, name, format)) in OBSERVED.iter().enumerate() {
            mpv.observe_property(index as u64, name, *format)?;
        }
        mpv.set_wakeup_callback(on_wakeup);
        let video = match target {
            VideoTarget::Window(_) => None,
            VideoTarget::Frames(on_frame) => Some(VideoOutput::spawn(mpv.clone(), on_frame)?),
        };
        Ok(Self {
            video,
            mpv,
            state: PlayerState::default(),
            has_file: false,
            sub_margin: None,
            rotation: 0,
            embedded,
            duration_growth: 0,
            source: None,
            channel: false,
            resume_options: config
                .options
                .iter()
                .filter(|(name, _)| RESUME_OPTIONS.contains(name))
                .cloned()
                .collect(),
        })
    }

    /// The software video output, when frames come to the UI.
    pub fn video(&self) -> Option<&VideoOutput> {
        self.video.as_ref()
    }

    /// Applies all pending mpv events to `state`.
    pub fn process_events(&mut self) -> Vec<Notice> {
        let mut notices = Vec::new();
        while let Some(event) = self.mpv.next_event() {
            match event {
                Event::PropertyChange { id, value, .. } => {
                    let Some((prop, _, _)) = usize::try_from(id).ok().and_then(|i| OBSERVED.get(i))
                    else {
                        continue;
                    };
                    if let Some(notice) = self.apply_property(*prop, value) {
                        notices.push(notice);
                    }
                }
                Event::StartFile => {
                    self.has_file = true;
                    self.state.seekable = None;
                    self.state.live_lag = None;
                    self.state.growing = false;
                    self.duration_growth = 0;
                    notices.push(Notice::StartFile);
                }
                Event::FileLoaded => notices.push(Notice::FileLoaded),
                Event::EndFile { error: Some(error) } => notices.push(Notice::PlaybackError(error)),
                Event::EndFile { error: None } | Event::VideoReconfig => {}
                Event::Shutdown => notices.push(Notice::Shutdown),
                Event::Log { level, prefix, text } => {
                    eprintln!("mpv [{level}] {prefix}: {text}");
                }
            }
        }
        notices
    }

    fn apply_property(&mut self, prop: Prop, value: PropertyValue) -> Option<Notice> {
        // These are observed without a value and re-read in full.
        match prop {
            Prop::TrackList => {
                self.state.tracks = self.read_tracks();
                self.apply_rotation();
                // A rotation turns the picture on its side.
                return self.refresh_video_size();
            }
            Prop::ChapterList => {
                self.state.chapters = self.read_chapters();
                return None;
            }
            Prop::Playlist => {
                self.state.playlist = self.read_playlist();
                return None;
            }
            Prop::Width | Prop::Height => return self.refresh_video_size(),
            Prop::CacheState => {
                self.state.seekable = self.read_seekable();
                return None;
            }
            _ => {}
        }
        let state = &mut self.state;
        let double = |v: &PropertyValue| match v {
            PropertyValue::Double(d) => Some(*d),
            _ => None,
        };
        let flag = |v: &PropertyValue| matches!(v, PropertyValue::Flag(true));
        let string = |v: PropertyValue| match v {
            PropertyValue::String(s) if !s.is_empty() => Some(s),
            _ => None,
        };
        match prop {
            Prop::TimePos => state.position = double(&value),
            Prop::Duration => {
                let old = state.duration;
                state.duration = double(&value);
                if let (Some(old), Some(new)) = (old, state.duration)
                    && new > old + 1.0
                {
                    // Once could be a better guess at a file's length;
                    // again is a live stream moving on.
                    // Saturating: a live stream grows all evening, and a
                    // u8 would overflow (a panic in debug builds).
                    self.duration_growth = self.duration_growth.saturating_add(1);
                    state.growing |= self.duration_growth >= 2;
                }
            }
            Prop::Pause => state.paused = flag(&value),
            Prop::Volume => state.volume = double(&value).unwrap_or(state.volume),
            Prop::Mute => state.muted = flag(&value),
            Prop::Speed => state.speed = double(&value).unwrap_or(1.0),
            Prop::SubDelay => state.sub_delay = double(&value).unwrap_or(0.0),
            Prop::SubScale => state.sub_scale = double(&value).unwrap_or(1.0),
            Prop::AudioDelay => state.audio_delay = double(&value).unwrap_or(0.0),
            Prop::SubVisibility => state.sub_visible = flag(&value),
            Prop::MediaTitle => state.media_title = string(value),
            Prop::Path => state.path = string(value),
            Prop::IdleActive => state.idle = flag(&value),
            Prop::VoConfigured => state.video_ready = flag(&value),
            Prop::EofReached => {
                // keep-open holds a finished file; a live stream finishing
                // means it dropped.
                if flag(&value) && (self.channel || state.is_live()) {
                    return Some(Notice::StreamEnded);
                }
            }
            Prop::PlaylistPos => {
                state.playlist_pos = match value {
                    PropertyValue::Int(i) => usize::try_from(i).ok(),
                    _ => None,
                };
            }
            Prop::TrackList
            | Prop::ChapterList
            | Prop::Playlist
            | Prop::Width
            | Prop::Height
            | Prop::CacheState => {}
        }
        None
    }

    /// The buffered range around playback, from `demuxer-cache-state`.
    fn read_seekable(&self) -> Option<(f64, f64)> {
        let text = self.mpv.get_property_string("demuxer-cache-state")?;
        let cache: serde_json::Value = serde_json::from_str(&text).ok()?;
        let ranges: Vec<(f64, f64)> = cache
            .get("seekable-ranges")?
            .as_array()?
            .iter()
            .filter_map(|r| Some((r.get("start")?.as_f64()?, r.get("end")?.as_f64()?)))
            .collect();
        let pos = self.state.position;
        // The range playback is in, else the latest.
        ranges
            .iter()
            .find(|(s, e)| pos.is_some_and(|p| p >= s - 1.0 && p <= e + 1.0))
            .or_else(|| ranges.iter().max_by(|a, b| a.1.total_cmp(&b.1)))
            .copied()
    }

    fn read_tracks(&self) -> Vec<Track> {
        let count = self.mpv.get_property_int("track-list/count").unwrap_or(0);
        (0..count)
            .filter_map(|i| {
                let key = |field: &str| format!("track-list/{i}/{field}");
                let get = |field: &str| self.mpv.get_property_string(&key(field));
                let int = |field: &str| self.mpv.get_property_int(&key(field));
                let flag = |field: &str| self.mpv.get_property_flag(&key(field)) == Some(true);
                Some(Track {
                    id: int("id")?,
                    kind: TrackKind::from_mpv(&get("type")?)?,
                    title: get("title"),
                    lang: get("lang"),
                    codec: get("codec"),
                    channels: int("demux-channel-count"),
                    sample_rate: int("demux-samplerate"),
                    rotation: int("demux-rotation"),
                    selected: flag("selected"),
                    default: flag("default"),
                    external: flag("external"),
                })
            })
            .collect()
    }

    /// Reads the size the picture is shown at, noting a change.
    fn refresh_video_size(&mut self) -> Option<Notice> {
        let size = match (self.mpv.get_property_int("dwidth"), self.mpv.get_property_int("dheight"))
        {
            (Some(w), Some(h)) if w > 0 && h > 0 => {
                let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
                // mpv's GPU output rotates after the filters that `dwidth`
                // and `dheight` describe, so a quarter turn swaps them.
                Some(if self.embedded && self.rotation % 180 == 90 { (h, w) } else { (w, h) })
            }
            _ => None,
        };
        if size == self.state.video_size {
            return None;
        }
        self.state.video_size = size;
        Some(Notice::VideoSizeChanged)
    }

    /// Rotates the video to match the selected track's metadata. The filter
    /// goes first in the chain so later ones (the flip) act on the upright picture.
    fn apply_rotation(&mut self) {
        let rotation = self
            .state
            .tracks_of(TrackKind::Video)
            .find(|t| t.selected)
            .and_then(|t| t.rotation)
            .unwrap_or(0)
            .rem_euclid(360);
        if rotation == self.rotation {
            return;
        }
        if self.embedded {
            // mpv's GPU output rotates by itself (`video-rotate`).
            self.rotation = rotation;
            return;
        }
        if self.rotation != 0 {
            self.run(&["vf", "remove", "@inari-rotate"]);
        }
        self.rotation = rotation;
        if let Some(filter) = rotation_filter(rotation) {
            self.run(&["vf", "pre", &format!("@inari-rotate:lavfi=[{filter}]")]);
        }
    }

    fn read_chapters(&self) -> Vec<Chapter> {
        let count = self.mpv.get_property_int("chapter-list/count").unwrap_or(0);
        let mut chapters: Vec<Chapter> = (0..count)
            .filter_map(|i| {
                Some(Chapter {
                    title: self
                        .mpv
                        .get_property_string(&format!("chapter-list/{i}/title"))
                        .filter(|t| !t.trim().is_empty()),
                    time: self.mpv.get_property_double(&format!("chapter-list/{i}/time"))?,
                })
            })
            .collect();
        chapters.sort_by(|a, b| a.time.total_cmp(&b.time));
        chapters
    }

    fn read_playlist(&self) -> Vec<PlaylistEntry> {
        let count = self.mpv.get_property_int("playlist/count").unwrap_or(0);
        (0..count)
            .filter_map(|i| {
                Some(PlaylistEntry {
                    filename: self.mpv.get_property_string(&format!("playlist/{i}/filename"))?,
                    title: self.mpv.get_property_string(&format!("playlist/{i}/title")),
                    current: self.mpv.get_property_flag(&format!("playlist/{i}/current"))
                        == Some(true),
                })
            })
            .collect()
    }

    fn run(&self, args: &[&str]) {
        if let Err(err) = self.mpv.command(args) {
            eprintln!("inari: {err:#}");
        }
    }

    /// Opens files. With `append`, they are added to the playlist (and played
    /// if nothing is playing); otherwise they replace it.
    pub fn open(&mut self, paths: &[PathBuf], append: bool) {
        if !append {
            self.save_position();
            self.leave_channels();
        }
        let append = append && !self.state.idle;
        if !append {
            self.source = paths.first().map(|p| p.to_string_lossy().into_owned());
        }
        for (i, path) in paths.iter().enumerate() {
            let path = path.to_string_lossy();
            let mode = if i == 0 && !append { "replace" } else { "append-play" };
            self.run(&["loadfile", &path, mode]);
        }
        if !append {
            self.set_paused(false);
        }
    }

    /// Plays an IPTV channel, titled with its name.
    pub fn open_channel(&mut self, url: &str, name: &str) {
        self.save_position();
        if !self.channel {
            self.channel = true;
            for name in RESUME_OPTIONS {
                self.set_string(name, "no");
            }
        }
        self.set_string("force-media-title", name);
        self.source = Some(url.to_owned());
        self.run(&["loadfile", url, "replace"]);
        self.set_paused(false);
    }

    /// Opens what was last opened again, as after it failed or dropped.
    pub fn reopen(&mut self) {
        let Some(source) = self.source.clone() else { return };
        self.run(&["loadfile", &source, "replace"]);
        self.set_paused(false);
    }

    /// The URL or file last opened in place of everything else.
    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    /// Stops playing, back to the empty player.
    pub fn stop(&mut self) {
        self.save_position();
        self.leave_channels();
        self.source = None;
        self.run(&["stop"]);
    }

    /// Back to files: their own titles, and resuming as the settings say.
    fn leave_channels(&mut self) {
        if std::mem::take(&mut self.channel) {
            self.set_string("force-media-title", "");
            for (name, value) in self.resume_options.clone() {
                self.set_string(name, &value);
            }
        }
    }

    fn set_string(&self, name: &str, value: &str) {
        if let Err(err) = self.mpv.set_property_string(name, value) {
            eprintln!("inari: {err:#}");
        }
    }

    /// Records the current position so the file resumes there next time.
    pub fn save_position(&self) {
        if self.has_file && !self.state.idle && !self.channel && !self.state.is_live() {
            self.run(&["write-watch-later-config"]);
        }
    }

    pub fn toggle_pause(&mut self) {
        if !self.state.paused {
            self.leave_live_edge();
        }
        // At the end of a file (keep-open), unpausing should start over.
        let at_end = match (self.state.position, self.state.duration) {
            (Some(pos), Some(dur)) => self.state.paused && dur - pos < 0.25,
            _ => false,
        };
        if at_end {
            self.run(&["seek", "0", "absolute"]);
        }
        self.run(&["cycle", "pause"]);
    }

    pub fn set_paused(&mut self, paused: bool) {
        if paused {
            self.leave_live_edge();
        }
        if let Err(err) = self.mpv.set_property_flag("pause", paused) {
            eprintln!("inari: {err:#}");
        }
    }

    pub fn seek_relative(&mut self, seconds: f64) {
        // A live stream's keyframes can be far apart, so a quick seek lands
        // seconds off: seek exactly there instead.
        let mode = if self.state.is_live() { "relative+exact" } else { "relative" };
        if self.live_seek(seconds) {
            self.run(&["seek", &seconds.to_string(), mode]);
        }
    }

    /// Moves by `seconds` (negative is back), landing on the exact frame
    /// rather than the nearest keyframe, so small steps don't get stuck.
    pub fn seek_relative_exact(&mut self, seconds: f64) {
        if self.live_seek(seconds) {
            self.run(&["seek", &seconds.to_string(), "relative+exact"]);
        }
    }

    /// Before a relative seek on a live stream: back leaves the live edge,
    /// and forward past it goes live instead. False when that's done it.
    fn live_seek(&mut self, seconds: f64) -> bool {
        if !self.state.is_live() {
            return true;
        }
        if seconds < 0.0 {
            self.leave_live_edge();
            return true;
        }
        if self.state.live_lag.is_none() {
            // Already live: there's nothing ahead.
            return false;
        }
        if self.state.behind_live() - seconds <= LIVE_SLACK {
            self.go_live();
            return false;
        }
        true
    }

    /// Marks playback as behind live, remembering how far the edge runs
    /// ahead of it when live, so the time behind can be told.
    fn leave_live_edge(&mut self) {
        if self.state.is_live()
            && self.state.live_lag.is_none()
            && let (Some((_, end)), Some(pos)) = (self.state.seekable, self.state.position)
        {
            self.state.live_lag = Some((end - pos).max(0.0));
        }
    }

    /// Back to the live edge of a stream watched behind it.
    pub fn go_live(&mut self) {
        let Some(lag) = self.state.live_lag.take() else { return };
        if let Some((_, end)) = self.state.seekable {
            self.run(&["seek", &(end - lag).to_string(), "absolute+exact"]);
        }
        self.set_paused(false);
    }

    /// Jumps to `seconds` from the start, landing on the exact frame.
    pub fn seek_to(&self, seconds: f64) {
        self.run(&["seek", &seconds.max(0.0).to_string(), "absolute+exact"]);
    }

    /// Seeks to a fraction of the duration. `exact` is slower but lands on
    /// the precise frame; use it when the user releases the seek bar.
    pub fn seek_fraction(&mut self, fraction: f32, exact: bool) {
        if let Some((start, edge)) = self.state.live_window() {
            // Along a live stream's buffer, with its right end the edge.
            if fraction >= 0.995 {
                if exact {
                    self.go_live();
                }
                return;
            }
            self.leave_live_edge();
            let time = start + f64::from(fraction) * (edge - start);
            let mode = if exact { "absolute+exact" } else { "absolute+keyframes" };
            if let Err(err) = self.mpv.command_async(&["seek", &time.to_string(), mode]) {
                eprintln!("inari: {err:#}");
            }
            return;
        }
        let mode = if exact { "absolute-percent+exact" } else { "absolute-percent+keyframes" };
        let percent = (f64::from(fraction) * 100.0).clamp(0.0, 100.0);
        if let Err(err) = self.mpv.command_async(&["seek", &percent.to_string(), mode]) {
            eprintln!("inari: {err:#}");
        }
    }

    pub fn frame_step(&self, forward: bool) {
        self.run(&[if forward { "frame-step" } else { "frame-back-step" }]);
    }

    pub fn set_volume(&mut self, volume: f64) {
        let volume = volume.clamp(0.0, VOLUME_MAX);
        if let Err(err) = self.mpv.set_property_double("volume", volume) {
            eprintln!("inari: {err:#}");
        }
        // Reflect immediately so sliders don't jump back before mpv's echo.
        self.state.volume = volume;
        if self.state.muted && volume > 0.0 {
            self.set_muted(false);
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        if let Err(err) = self.mpv.set_property_flag("mute", muted) {
            eprintln!("inari: {err:#}");
        }
        self.state.muted = muted;
    }

    pub fn set_speed(&mut self, speed: f64) {
        let speed = speed.clamp(0.1, 8.0);
        if let Err(err) = self.mpv.set_property_double("speed", speed) {
            eprintln!("inari: {err:#}");
        }
        self.state.speed = speed;
    }

    /// Moves to the next or previous preset speed.
    pub fn step_speed(&mut self, faster: bool) {
        let current = self.state.speed;
        let next = if faster {
            SPEED_STEPS.iter().copied().find(|s| *s > current + 1e-6)
        } else {
            SPEED_STEPS.iter().rev().copied().find(|s| *s < current - 1e-6)
        };
        if let Some(speed) = next {
            self.set_speed(speed);
        }
    }

    pub fn select_track(&self, kind: TrackKind, id: Option<i64>) {
        let value = id.map_or_else(|| "no".to_owned(), |id| id.to_string());
        if let Err(err) = self.mpv.set_property_string(kind.property(), &value) {
            eprintln!("inari: {err:#}");
        }
    }

    pub fn cycle_track(&self, kind: TrackKind) {
        self.run(&["cycle", kind.property()]);
    }

    pub fn add_subtitle(&self, path: &Path) {
        self.run(&["sub-add", &path.to_string_lossy(), "select"]);
    }

    pub fn adjust_sub_delay(&mut self, delta: f64) {
        let delay = ((self.state.sub_delay + delta) * 10.0).round() / 10.0;
        if let Err(err) = self.mpv.set_property_double("sub-delay", delay) {
            eprintln!("inari: {err:#}");
        }
        self.state.sub_delay = delay;
    }

    pub fn set_sub_delay(&mut self, delay: f64) {
        self.adjust_sub_delay(delay - self.state.sub_delay);
    }

    /// Shifts audio relative to video; positive delays the audio.
    pub fn adjust_audio_delay(&mut self, delta: f64) {
        let delay = ((self.state.audio_delay + delta) * 20.0).round() / 20.0;
        if let Err(err) = self.mpv.set_property_double("audio-delay", delay) {
            eprintln!("inari: {err:#}");
        }
        self.state.audio_delay = delay;
    }

    pub fn set_audio_delay(&mut self, delay: f64) {
        self.adjust_audio_delay(delay - self.state.audio_delay);
    }

    /// Subtitle size multiplier, kept between 0.5× and 3×.
    pub fn set_sub_scale(&mut self, scale: f64) {
        // Round to 5% so stepping always lands on round sizes.
        let scale = ((scale * 20.0).round() / 20.0).clamp(0.5, 3.0);
        if let Err(err) = self.mpv.set_property_double("sub-scale", scale) {
            eprintln!("inari: {err:#}");
        }
        self.state.sub_scale = scale;
    }

    /// Distance of subtitles from the bottom, in mpv's 720-line units.
    pub fn set_sub_margin(&mut self, margin: f64) {
        let margin = margin.round();
        if self.sub_margin == Some(margin) {
            return;
        }
        self.sub_margin = Some(margin);
        if let Err(err) = self.mpv.set_property_string("sub-margin-y", &margin.to_string()) {
            eprintln!("inari: {err:#}");
        }
    }

    /// Applies options from the settings while running. Language and
    /// auto-load preferences take effect from the next file.
    pub fn apply_options(&mut self, options: &[(&'static str, String)]) {
        for (name, value) in options {
            if RESUME_OPTIONS.contains(name) {
                self.resume_options.retain(|(n, _)| n != name);
                self.resume_options.push((name, value.clone()));
                if self.channel {
                    continue;
                }
            }
            if let Err(err) =
                self.mpv.set_property_string(name, output_option(self.embedded, name, value))
            {
                eprintln!("inari: {err:#}");
            }
            if *name == "sub-scale"
                && let Ok(scale) = value.parse()
            {
                self.state.sub_scale = scale;
            }
        }
    }

    pub fn toggle_loop(&mut self) {
        let looping = !self.state.looping;
        let value = if looping { "inf" } else { "no" };
        if let Err(err) = self.mpv.set_property_string("loop-file", value) {
            eprintln!("inari: {err:#}");
        }
        self.state.looping = looping;
    }

    /// Mirrors the video. With mpv's GPU output the frames stay on the
    /// graphics card, where filters such as `hflip` can't reach them, so a
    /// small shader mirrors the picture instead. The software output uses a
    /// labelled filter, so toggling it again removes exactly that one.
    pub fn toggle_flip(&mut self) {
        let flipped = !self.state.flipped;
        if self.embedded {
            let shader = std::env::temp_dir().join("inari-hflip.glsl");
            if flipped && let Err(err) = std::fs::write(&shader, HFLIP_SHADER) {
                eprintln!("inari: can't write {}: {err}", shader.display());
                return;
            }
            let shader = shader.to_string_lossy();
            let action = if flipped { "append" } else { "remove" };
            self.run(&["change-list", "glsl-shaders", action, &shader]);
        } else {
            self.run(&["vf", "toggle", "@inari-hflip:hflip"]);
        }
        self.state.flipped = flipped;
    }

    /// Sets the speed in 0.05 steps, the granularity of the speed slider.
    pub fn nudge_speed(&mut self, delta: f64) {
        let speed = ((self.state.speed + delta) * 20.0).round() / 20.0;
        self.set_speed(speed.clamp(SPEED_SLIDER_MIN, 4.0));
    }

    pub fn toggle_sub_visibility(&mut self) {
        let visible = !self.state.sub_visible;
        if let Err(err) = self.mpv.set_property_flag("sub-visibility", visible) {
            eprintln!("inari: {err:#}");
        }
        self.state.sub_visible = visible;
    }

    pub fn playlist_play(&self, index: usize) {
        self.run(&["playlist-play-index", &index.to_string()]);
    }

    pub fn playlist_remove(&self, index: usize) {
        self.run(&["playlist-remove", &index.to_string()]);
    }

    pub fn playlist_next(&self) {
        self.run(&["playlist-next"]);
    }

    pub fn playlist_prev(&self) {
        self.run(&["playlist-prev"]);
    }

    pub fn screenshot(&self) {
        self.run(&["screenshot", "subtitles"]);
    }
}

/// Formats seconds as `m:ss` or `h:mm:ss`.
/// Index of the chapter playing at `time`: the last one starting at or before it.
pub fn chapter_index(chapters: &[Chapter], time: f64) -> Option<usize> {
    // A little slack so a seek to a chapter's start counts as inside it.
    chapters.iter().rposition(|c| c.time <= time + 0.05)
}

/// The seek bar's segments as (start, end) fractions of `duration`, split at
/// each chapter start. One segment covering everything when there are no
/// chapters (or none inside the file).
pub fn chapter_segments(chapters: &[Chapter], duration: f64) -> Vec<(f32, f32)> {
    let mut cuts = vec![0.0_f32];
    if duration > 0.0 {
        for chapter in chapters {
            let fraction = (chapter.time / duration) as f32;
            // Skip marks at the very ends or on top of the previous one.
            if fraction > 0.002
                && fraction < 0.998
                && cuts.last().is_some_and(|l| fraction - l > 0.002)
            {
                cuts.push(fraction);
            }
        }
    }
    cuts.push(1.0);
    cuts.windows(2).map(|w| (w[0], w[1])).collect()
}

/// Whether `text` is a link mpv streams (https://, rtmp://, …) rather than
/// a file path. A drive letter ("C:\") is too short to be a scheme.
pub fn is_url(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, rest)| {
        scheme.len() > 1
            && !rest.is_empty()
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

pub fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() { seconds.max(0.0) as u64 } else { 0 };
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// An mpv user shader that mirrors the finished picture left to right.
/// It runs on the output, after scaling and rotation, so it always flips
/// what's on screen horizontally.
const HFLIP_SHADER: &str = "//!HOOK OUTPUT
//!BIND HOOKED
//!DESC Inari: flip horizontally
vec4 hook() {
    return HOOKED_tex(vec2(1.0 - HOOKED_pos.x, HOOKED_pos.y));
}
";

/// Adjusts a settings-driven option to the video output: mpv's own GPU
/// output can keep hardware-decoded frames on the GPU, where the software
/// renderer needs them copied back.
fn output_option<'a>(embedded: bool, name: &str, value: &'a str) -> &'a str {
    match (embedded, name, value) {
        (true, "hwdec", "auto-copy-safe") => "auto-safe",
        _ => value,
    }
}

/// The lavfi filter that turns a picture rotated by `degrees` (clockwise)
/// upright; `None` for no rotation or angles that aren't right angles.
fn rotation_filter(degrees: i64) -> Option<&'static str> {
    match degrees {
        90 => Some("transpose=clock"),
        180 => Some("hflip,vflip"),
        270 => Some("transpose=cclock"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_filters_cover_right_angles() {
        assert_eq!(rotation_filter(90), Some("transpose=clock"));
        assert_eq!(rotation_filter(180), Some("hflip,vflip"));
        assert_eq!(rotation_filter(270), Some("transpose=cclock"));
        assert_eq!(rotation_filter(0), None);
        assert_eq!(rotation_filter(45), None);
    }

    #[test]
    fn formats_time() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3725.0), "1:02:05");
        assert_eq!(format_time(f64::NAN), "0:00");
        assert_eq!(format_time(-3.0), "0:00");
    }

    #[test]
    fn track_label_prefers_language_then_title() {
        let track = Track {
            id: 2,
            kind: TrackKind::Audio,
            title: Some("Commentary".into()),
            lang: Some("eng".into()),
            codec: Some("aac".into()),
            channels: Some(6),
            sample_rate: Some(48000),
            rotation: None,
            default: true,
            selected: false,
            external: false,
        };
        assert_eq!(track.label(), "English · Commentary");
        assert_eq!(track.details(), "AAC · 5.1 · 48 kHz");
    }

    #[test]
    fn track_details_format_fractional_rates() {
        let track = Track {
            id: 1,
            kind: TrackKind::Audio,
            title: None,
            lang: None,
            codec: Some("eac3".into()),
            channels: Some(2),
            sample_rate: Some(44100),
            rotation: None,
            default: false,
            selected: true,
            external: false,
        };
        assert_eq!(track.details(), "E-AC-3 · Stereo · 44.1 kHz");
    }

    #[test]
    fn track_label_falls_back_to_id() {
        let track = Track {
            id: 3,
            kind: TrackKind::Subtitle,
            title: None,
            lang: None,
            codec: None,
            channels: None,
            sample_rate: None,
            rotation: None,
            default: false,
            selected: false,
            external: true,
        };
        assert_eq!(track.label(), "Track 3");
        assert_eq!(track.details(), "External");
    }

    #[test]
    fn sub_margin_clears_overlay() {
        // 16:9 video filling a 16:9 window: the overlay covers it directly.
        let margin = sub_margin_for_overlay((1280.0, 720.0), 16.0 / 9.0, 120.0);
        assert!((margin - (DEFAULT_SUB_MARGIN + 120.0)).abs() < 1e-3);
        // Wide letterboxing below the video leaves no overlap.
        let margin = sub_margin_for_overlay((1280.0, 1000.0), 16.0 / 9.0, 120.0);
        assert!((margin - DEFAULT_SUB_MARGIN).abs() < 1e-3);
    }

    #[test]
    fn progress_handles_missing_duration() {
        let mut state = PlayerState::default();
        assert_eq!(state.progress(), 0.0);
        state.position = Some(30.0);
        state.duration = Some(120.0);
        assert!((state.progress() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn live_streams_have_no_length() {
        let mut state = PlayerState { idle: false, ..PlayerState::default() };
        assert!(!state.is_live(), "not playing yet");
        state.position = Some(12.0);
        assert!(state.is_live());
        assert_eq!(state.progress(), 1.0);
        state.duration = Some(60.0);
        assert!(!state.is_live());
    }

    #[test]
    fn follows_the_live_edge() {
        let mut state = PlayerState {
            idle: false,
            position: Some(100.0),
            seekable: Some((40.0, 120.0)),
            ..PlayerState::default()
        };
        // Watching live: playback is the edge, 20 s behind the newest data.
        assert!(state.is_live());
        assert_eq!(state.live_window(), Some((40.0, 100.0)));
        assert_eq!(state.progress(), 1.0);
        assert_eq!(state.behind_live(), 0.0);
        // Gone back 30 s while the stream moved on 10 s.
        state.live_lag = Some(20.0);
        state.position = Some(70.0);
        state.seekable = Some((50.0, 130.0));
        assert_eq!(state.live_window(), Some((50.0, 110.0)));
        assert_eq!(state.behind_live(), 40.0);
        assert!((state.progress() - 1.0 / 3.0).abs() < 1e-6);
        // Too little buffered yet for a bar.
        state.seekable = Some((65.0, 80.0));
        assert_eq!(state.live_window(), None);
    }

    #[test]
    fn recognises_urls() {
        assert!(is_url("https://example.com/live/index.m3u8"));
        assert!(is_url("rtmp://example.com/app/stream"));
        assert!(is_url("hls+https://example.com/a"));
        assert!(!is_url(r"C:\Videos\movie.mkv"));
        assert!(!is_url("C://Videos/movie.mkv"));
        assert!(!is_url("movie.m3u8"));
        assert!(!is_url("https://"));
    }

    fn chapters(times: &[f64]) -> Vec<Chapter> {
        times.iter().map(|&time| Chapter { title: None, time }).collect()
    }

    #[test]
    fn finds_the_current_chapter() {
        let list = chapters(&[0.0, 60.0, 150.0]);
        assert_eq!(chapter_index(&list, 0.0), Some(0));
        assert_eq!(chapter_index(&list, 59.0), Some(0));
        assert_eq!(chapter_index(&list, 60.0), Some(1));
        assert_eq!(chapter_index(&list, 59.98), Some(1));
        assert_eq!(chapter_index(&list, 400.0), Some(2));
        assert_eq!(chapter_index(&chapters(&[10.0]), 5.0), None);
        assert_eq!(chapter_index(&[], 5.0), None);
    }

    #[test]
    fn splits_the_seek_bar_at_chapters() {
        assert_eq!(chapter_segments(&[], 100.0), vec![(0.0, 1.0)]);
        assert_eq!(
            chapter_segments(&chapters(&[0.0, 25.0, 50.0]), 100.0),
            vec![(0.0, 0.25), (0.25, 0.5), (0.5, 1.0)]
        );
        // Marks past the end and duplicates are ignored.
        assert_eq!(
            chapter_segments(&chapters(&[50.0, 50.0, 120.0]), 100.0),
            vec![(0.0, 0.5), (0.5, 1.0)]
        );
        assert_eq!(chapter_segments(&chapters(&[50.0]), 0.0), vec![(0.0, 1.0)]);
    }
}
