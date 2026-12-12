//! Colours and fonts. The interface floats over video, so everything sits on
//! translucent dark surfaces with near-white text (well above WCAG AA).

use gpui::{Hsla, Rgba, rgb, rgba};

pub fn text() -> Rgba {
    rgba(0xf5f5f7f0)
}

/// Secondary text: ~#a8a8ad on the panel colour, a 7:1 contrast ratio.
pub fn text_muted() -> Rgba {
    rgba(0xffffffa6)
}

pub fn panel() -> Rgba {
    rgba(0x1c1c1ff0)
}

pub fn panel_border() -> Rgba {
    rgba(0xffffff1f)
}

pub fn hover() -> Rgba {
    rgba(0xffffff1a)
}

pub fn pressed() -> Rgba {
    rgba(0xffffff2e)
}

pub fn track() -> Rgba {
    rgba(0xffffff40)
}

/// Inari red, after the torii gates of Inari shrines. Kept for things that
/// need attention (errors, volume boost); active states are neutral white.
pub fn danger() -> Rgba {
    rgb(0xe5484d)
}

/// The dot by "Live" while a stream is watched at its live edge: the
/// bright red viewers know from live video elsewhere.
pub fn live() -> Rgba {
    rgb(0xff3040)
}

/// Fill of active controls: switches, the seek bar, the selected preset.
pub fn active() -> Rgba {
    rgb(0xf5f5f7)
}

/// Text and knobs drawn on top of [`active`].
pub fn on_active() -> Rgba {
    rgb(0x1c1c1f)
}

/// Background of the selected row in a list (current playlist entry).
pub fn selected() -> Rgba {
    rgba(0xffffff24)
}

pub fn backdrop() -> Hsla {
    gpui::black()
}

pub fn welcome_backdrop() -> Rgba {
    rgb(0x141416)
}

pub const FONT: &str = if cfg!(target_os = "windows") {
    "Segoe UI"
} else if cfg!(target_os = "macos") {
    ".SystemUIFont"
} else {
    "Noto Sans"
};

/// The sidebars (playlist, Settings) sit over video for long stretches, so
/// they're solid to keep their text readable whatever is playing.
pub fn sidebar() -> Rgba {
    rgb(0x161618)
}

/// Frosted glass for the dock's round buttons: a dark tint that mutes
/// the picture, a milky wash on top and a bright rim.
pub fn glass() -> Rgba {
    rgba(0x14141c73)
}

pub fn glass_wash() -> Rgba {
    rgba(0xe6e6f024)
}

pub fn glass_wash_hover() -> Rgba {
    rgba(0xe6e6f040)
}

pub fn glass_rim() -> Rgba {
    rgba(0xffffff40)
}

pub fn glass_shadow() -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., 0.30),
        offset: gpui::point(gpui::px(0.), gpui::px(6.)),
        blur_radius: gpui::px(20.),
        spread_radius: gpui::px(0.),
    }]
}

/// Larger type, such as the title over the video: Windows 11's display cut
/// of Segoe UI, drawn for big sizes.
pub const FONT_DISPLAY: &str =
    if cfg!(target_os = "windows") { "Segoe UI Variable Display" } else { FONT };

/// The deep shadow under a menu floating over the video.
pub fn menu_shadow() -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: gpui::hsla(0., 0., 0., 0.6),
        offset: gpui::point(gpui::px(0.), gpui::px(16.)),
        blur_radius: gpui::px(34.),
        spread_radius: gpui::px(0.),
    }]
}

/// Good news, such as a new version: a soft green.
pub fn success() -> Rgba {
    rgb(0x4ade80)
}

/// A faint green behind a [`success`] glyph.
pub fn success_wash() -> Rgba {
    rgba(0x4ade8026)
}

/// A faint red behind a [`danger`] glyph.
pub fn danger_wash() -> Rgba {
    rgba(0xe5484d26)
}
