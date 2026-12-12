//! Icons compiled into the binary and served to GPUI's `svg()` element.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

/// Declares the `Icon` enum and embeds `assets/icons/<file>.svg` for each
/// variant, so a typo is a compile error rather than a blank button.
macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($variant),*
        }

        impl Icon {
            #[cfg(test)]
            const ALL: &[Icon] = &[$(Icon::$variant),*];

            pub fn path(self) -> &'static str {
                match self {
                    $(Icon::$variant => concat!("icons/", $file, ".svg")),*
                }
            }
        }

        static ICONS: &[(&str, &[u8])] = &[
            $((concat!("icons/", $file, ".svg"), include_bytes!(concat!("../assets/icons/", $file, ".svg")))),*
        ];
    };
}

icons! {
    Alert => "alert",
    Camera => "camera",
    Chapters => "chapters",
    Check => "check",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    Close => "close",
    Download => "download",
    Eye => "eye",
    EyeOff => "eye-off",
    FastForward => "fast-forward",
    FastRewind => "fast-rewind",
    Film => "film",
    Flip => "flip",
    Forward => "forward",
    Grip => "grip",
    Fullscreen => "fullscreen",
    FullscreenExit => "fullscreen-exit",
    Guide => "guide",
    Headphones => "headphones",
    Info => "info",
    Keyboard => "keyboard",
    Link => "link",
    Minus => "minus",
    Mouse => "mouse",
    Music => "music",
    Pause => "pause",
    Play => "play",
    Playlist => "playlist",
    Plus => "plus",
    Refresh => "refresh",
    Repeat => "repeat",
    Reset => "reset",
    Restart => "restart",
    Search => "search",
    Rewind => "rewind",
    Settings => "settings",
    SkipBack => "skip-back",
    SkipForward => "skip-forward",
    Speed => "speed",
    Star => "star",
    StarFilled => "star-filled",
    Subtitles => "subtitles",
    Tv => "tv",
    Volume => "volume",
    VolumeLow => "volume-low",
    VolumeMute => "volume-mute",
    WindowClose => "window-close",
    WindowMax => "window-max",
    WindowMin => "window-min",
    WindowRestore => "window-restore",
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_embedded_and_valid_svg() {
        for icon in Icon::ALL {
            let bytes = Assets.load(icon.path()).unwrap().expect("embedded");
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.trim_start().starts_with("<svg"), "{} is not an SVG", icon.path());
        }
    }
}
