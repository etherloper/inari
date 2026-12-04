//! User preferences, edited in the Settings pane and saved as `key = value`
//! lines in the data directory.

use std::path::PathBuf;

use crate::storage;

/// A preferred track language. `Auto` leaves the choice to the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Auto,
    English,
    Japanese,
    Spanish,
    French,
    German,
    Italian,
    Portuguese,
    Russian,
    Korean,
    Chinese,
}

impl Language {
    pub const ALL: [Language; 11] = [
        Language::Auto,
        Language::English,
        Language::Japanese,
        Language::Spanish,
        Language::French,
        Language::German,
        Language::Italian,
        Language::Portuguese,
        Language::Russian,
        Language::Korean,
        Language::Chinese,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Language::Auto => "Automatic",
            Language::English => "English",
            Language::Japanese => "Japanese",
            Language::Spanish => "Spanish",
            Language::French => "French",
            Language::German => "German",
            Language::Italian => "Italian",
            Language::Portuguese => "Portuguese",
            Language::Russian => "Russian",
            Language::Korean => "Korean",
            Language::Chinese => "Chinese",
        }
    }

    /// The codes files tag tracks with, as mpv's `alang`/`slang` lists.
    fn mpv_codes(self) -> &'static str {
        match self {
            Language::Auto => "",
            Language::English => "en,eng",
            Language::Japanese => "ja,jpn",
            Language::Spanish => "es,spa",
            Language::French => "fr,fre,fra",
            Language::German => "de,ger,deu",
            Language::Italian => "it,ita",
            Language::Portuguese => "pt,por",
            Language::Russian => "ru,rus",
            Language::Korean => "ko,kor",
            Language::Chinese => "zh,chi,zho",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Language::Auto => "auto",
            other => other.mpv_codes().split(',').next().unwrap_or("auto"),
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == key)
    }
}

/// What the scroll wheel does over the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAction {
    Volume,
    Seek,
    Nothing,
}

impl ScrollAction {
    pub const ALL: [ScrollAction; 3] =
        [ScrollAction::Volume, ScrollAction::Seek, ScrollAction::Nothing];

    pub fn name(self) -> &'static str {
        match self {
            ScrollAction::Volume => "Volume",
            ScrollAction::Seek => "Seek",
            ScrollAction::Nothing => "Nothing",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ScrollAction::Volume => "volume",
            ScrollAction::Seek => "seek",
            ScrollAction::Nothing => "nothing",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }
}

/// Which control dock to show over the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockStyle {
    /// A full-width bar along the bottom edge, like YouTube's player.
    Bar,
    /// A rounded panel floating above the video, like IINA's.
    Floating,
}

impl DockStyle {
    pub const ALL: [DockStyle; 2] = [DockStyle::Bar, DockStyle::Floating];

    pub fn name(self) -> &'static str {
        match self {
            DockStyle::Bar => "Bar",
            DockStyle::Floating => "Floating",
        }
    }

    fn key(self) -> &'static str {
        match self {
            DockStyle::Bar => "bar",
            DockStyle::Floating => "floating",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }
}

pub const SEEK_STEPS: [u32; 4] = [5, 10, 15, 30];
pub const HIDE_DELAYS: [u32; 4] = [1, 2, 3, 5];

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    // General
    pub resume_playback: bool,
    pub fit_window_to_video: bool,
    pub remember_recent: bool,
    // Video & audio
    pub hardware_decoding: bool,
    /// Volume each session starts at, in percent (0–100).
    pub default_volume: u32,
    pub audio_language: Language,
    // Subtitles
    pub auto_load_subtitles: bool,
    pub subtitle_language: Language,
    /// Default subtitle size, in percent.
    pub subtitle_size: u32,
    // Controls
    /// Seconds the arrow keys (and wheel, when it seeks) jump.
    pub seek_step: u32,
    pub scroll_action: ScrollAction,
    pub dock_style: DockStyle,
    /// Seconds without mouse movement before the controls hide.
    pub hide_controls_after: u32,
    pub show_remaining_time: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            resume_playback: true,
            fit_window_to_video: true,
            remember_recent: true,
            hardware_decoding: true,
            default_volume: 100,
            audio_language: Language::Auto,
            auto_load_subtitles: true,
            subtitle_language: Language::Auto,
            subtitle_size: 100,
            seek_step: 5,
            scroll_action: ScrollAction::Volume,
            dock_style: DockStyle::Bar,
            hide_controls_after: 2,
            show_remaining_time: false,
        }
    }
}

impl gpui::Global for Settings {}

impl Settings {
    /// mpv options that follow these settings, applied at startup and again
    /// whenever the settings change.
    pub fn mpv_options(&self) -> Vec<(&'static str, String)> {
        let yes_no = |on: bool| if on { "yes" } else { "no" }.to_owned();
        vec![
            // Copy-back hardware decoding: the GPU decodes, frames come back
            // to system memory for the software renderer.
            ("hwdec", if self.hardware_decoding { "auto-copy-safe" } else { "no" }.to_owned()),
            ("save-position-on-quit", yes_no(self.resume_playback)),
            ("resume-playback", yes_no(self.resume_playback)),
            ("sub-auto", if self.auto_load_subtitles { "fuzzy" } else { "no" }.to_owned()),
            ("alang", self.audio_language.mpv_codes().to_owned()),
            ("slang", self.subtitle_language.mpv_codes().to_owned()),
            ("sub-scale", format!("{:.2}", f64::from(self.subtitle_size) / 100.0)),
        ]
    }

    pub fn load() -> Self {
        let Some(file) = settings_file() else { return Self::default() };
        match std::fs::read_to_string(&file) {
            Ok(text) => Self::from_text(&text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(err) => {
                eprintln!("inari: can't read {}: {err}", file.display());
                Self::default()
            }
        }
    }

    pub fn save(&self) {
        let Some(file) = settings_file() else { return };
        let result = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, self.to_text()));
        if let Err(err) = result {
            eprintln!("inari: can't save {}: {err}", file.display());
        }
    }

    fn to_text(&self) -> String {
        let flag = |on: bool| if on { "true" } else { "false" };
        [
            ("resume_playback", flag(self.resume_playback).to_owned()),
            ("fit_window_to_video", flag(self.fit_window_to_video).to_owned()),
            ("remember_recent", flag(self.remember_recent).to_owned()),
            ("hardware_decoding", flag(self.hardware_decoding).to_owned()),
            ("default_volume", self.default_volume.to_string()),
            ("audio_language", self.audio_language.key().to_owned()),
            ("auto_load_subtitles", flag(self.auto_load_subtitles).to_owned()),
            ("subtitle_language", self.subtitle_language.key().to_owned()),
            ("subtitle_size", self.subtitle_size.to_string()),
            ("seek_step", self.seek_step.to_string()),
            ("scroll_action", self.scroll_action.key().to_owned()),
            ("dock_style", self.dock_style.key().to_owned()),
            ("hide_controls_after", self.hide_controls_after.to_string()),
            ("show_remaining_time", flag(self.show_remaining_time).to_owned()),
        ]
        .iter()
        .map(|(key, value)| format!("{key} = {value}\n"))
        .collect()
    }

    /// Reads `key = value` lines. Unknown keys and bad values are skipped, so
    /// a hand-edited or older file never stops Inari from starting.
    fn from_text(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            let flag = value.parse::<bool>().ok();
            let number = value.parse::<u32>().ok();
            let s = &mut settings;
            match key {
                "resume_playback" => s.resume_playback = flag.unwrap_or(s.resume_playback),
                "fit_window_to_video" => {
                    s.fit_window_to_video = flag.unwrap_or(s.fit_window_to_video);
                }
                "remember_recent" => s.remember_recent = flag.unwrap_or(s.remember_recent),
                "hardware_decoding" => s.hardware_decoding = flag.unwrap_or(s.hardware_decoding),
                "default_volume" => {
                    s.default_volume = number.map_or(s.default_volume, |v| v.min(100));
                }
                "audio_language" => {
                    s.audio_language = Language::from_key(value).unwrap_or(s.audio_language);
                }
                "auto_load_subtitles" => {
                    s.auto_load_subtitles = flag.unwrap_or(s.auto_load_subtitles);
                }
                "subtitle_language" => {
                    s.subtitle_language = Language::from_key(value).unwrap_or(s.subtitle_language);
                }
                "subtitle_size" => {
                    s.subtitle_size = number.map_or(s.subtitle_size, |v| v.clamp(50, 300));
                }
                "seek_step" => {
                    s.seek_step = number.filter(|v| SEEK_STEPS.contains(v)).unwrap_or(s.seek_step);
                }
                "scroll_action" => {
                    s.scroll_action = ScrollAction::from_key(value).unwrap_or(s.scroll_action);
                }
                "dock_style" => {
                    s.dock_style = DockStyle::from_key(value).unwrap_or(s.dock_style);
                }
                "hide_controls_after" => {
                    s.hide_controls_after =
                        number.filter(|v| HIDE_DELAYS.contains(v)).unwrap_or(s.hide_controls_after);
                }
                "show_remaining_time" => {
                    s.show_remaining_time = flag.unwrap_or(s.show_remaining_time);
                }
                _ => {}
            }
        }
        settings
    }
}

fn settings_file() -> Option<PathBuf> {
    storage::data_dir().map(|dir| dir.join("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text() {
        let settings = Settings {
            resume_playback: false,
            default_volume: 65,
            audio_language: Language::Japanese,
            subtitle_language: Language::English,
            subtitle_size: 120,
            seek_step: 10,
            scroll_action: ScrollAction::Seek,
            dock_style: DockStyle::Floating,
            hide_controls_after: 5,
            show_remaining_time: true,
            ..Settings::default()
        };
        assert_eq!(Settings::from_text(&settings.to_text()), settings);
    }

    #[test]
    fn ignores_unknown_keys_and_bad_values() {
        let settings = Settings::from_text(
            "nonsense\nseek_step = 7\naudio_language = klingon\ndefault_volume = 999\nfoo = bar\n",
        );
        assert_eq!(settings.seek_step, 5);
        assert_eq!(settings.audio_language, Language::Auto);
        assert_eq!(settings.default_volume, 100);
    }

    #[test]
    fn languages_map_to_mpv_codes() {
        let settings = Settings { subtitle_language: Language::French, ..Settings::default() };
        let options = settings.mpv_options();
        let slang = options.iter().find(|(k, _)| *k == "slang").map(|(_, v)| v.as_str());
        assert_eq!(slang, Some("fr,fre,fra"));
        assert!(options.iter().any(|(k, v)| *k == "alang" && v.is_empty()));
    }
}
