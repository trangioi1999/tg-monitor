//! Colours and metrics of the TG Monitor mockups, in a dark and a light palette.

use crate::core::config::ThemePref;
use crate::core::state::ProviderId;

/// Straight (non-premultiplied) RGBA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba(r, g, b, 255)
    }
    pub const fn with_alpha(self, a: u8) -> Rgba {
        Rgba(self.0, self.1, self.2, a)
    }
    pub fn to_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.0, self.1, self.2, self.3)
    }
}

/// Brand colours of a provider: the accent for rings and bars, and its plan tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brand {
    pub accent: Rgba,
    pub tag_bg: Rgba,
    pub tag_fg: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    /// Panel fill. The mockup's glass is nearly opaque here: the desktop behind a
    /// widget is not blurred, so text needs a calm background to stay readable.
    pub panel: Rgba,
    pub border: Rgba,
    pub shadow: Rgba,
    pub text: Rgba,
    pub sub: Rgba,
    pub faint: Rgba,
    pub muted: Rgba,
    pub rule: Rgba,
    pub track: Rgba,
    /// Filled button and group background.
    pub btn: Rgba,
    pub btn_fg: Rgba,
    pub gear: Rgba,
    pub hover: Rgba,
    pub green: Rgba,
    pub green_dot: Rgba,
    pub green_bg: Rgba,
    pub footer: Rgba,
    pub idle: Rgba,
    pub amber: Rgba,
    pub red: Rgba,
    /// Primary button (white on dark, ink on light).
    pub primary: Rgba,
    pub primary_fg: Rgba,
    /// Switches and the selected tab.
    pub blue: Rgba,
    pub new_bg: Rgba,
    pub new_fg: Rgba,
    pub cpu: Rgba,
    pub ram: Rgba,
    pub claude: Brand,
    pub kiro: Brand,
    pub codex: Brand,
    pub gemini: Brand,
    pub antigravity: Brand,
}

pub const DARK: Palette = Palette {
    dark: true,
    panel: Rgba(24, 29, 45, 255),
    border: Rgba(255, 255, 255, 26),
    shadow: Rgba(0, 0, 0, 110),
    text: Rgba::rgb(238, 241, 248),
    sub: Rgba::rgb(154, 163, 184),
    faint: Rgba::rgb(135, 144, 166),
    muted: Rgba::rgb(201, 207, 220),
    rule: Rgba(255, 255, 255, 18),
    track: Rgba(255, 255, 255, 26),
    btn: Rgba(255, 255, 255, 20),
    btn_fg: Rgba::rgb(223, 228, 239),
    gear: Rgba::rgb(185, 193, 212),
    hover: Rgba(255, 255, 255, 16),
    green: Rgba::rgb(110, 231, 160),
    green_dot: Rgba::rgb(74, 222, 128),
    green_bg: Rgba(74, 222, 128, 36),
    footer: Rgba(0, 0, 0, 46),
    idle: Rgba::rgb(124, 132, 153),
    amber: Rgba::rgb(251, 191, 36),
    red: Rgba::rgb(248, 113, 113),
    primary: Rgba::rgb(238, 241, 248),
    primary_fg: Rgba::rgb(20, 24, 36),
    blue: Rgba::rgb(59, 130, 246),
    new_bg: Rgba(59, 130, 246, 46),
    new_fg: Rgba::rgb(143, 182, 255),
    cpu: Rgba::rgb(96, 165, 250),
    ram: Rgba::rgb(52, 211, 153),
    claude: Brand {
        accent: Rgba::rgb(224, 138, 107),
        tag_bg: Rgba(217, 119, 87, 46),
        tag_fg: Rgba::rgb(240, 164, 135),
    },
    kiro: Brand {
        accent: Rgba::rgb(165, 116, 255),
        tag_bg: Rgba(144, 70, 255, 56),
        tag_fg: Rgba::rgb(196, 166, 255),
    },
    codex: Brand {
        accent: Rgba::rgb(122, 157, 255),
        tag_bg: Rgba(122, 157, 255, 46),
        tag_fg: Rgba::rgb(170, 192, 255),
    },
    gemini: Brand {
        accent: Rgba::rgb(77, 152, 255),
        tag_bg: Rgba(49, 134, 255, 46),
        tag_fg: Rgba::rgb(150, 190, 255),
    },
    antigravity: Brand {
        accent: Rgba::rgb(52, 199, 120),
        tag_bg: Rgba(0, 185, 92, 46),
        tag_fg: Rgba::rgb(130, 225, 170),
    },
};

pub const LIGHT: Palette = Palette {
    dark: false,
    panel: Rgba(246, 248, 253, 255),
    border: Rgba(15, 23, 42, 26),
    shadow: Rgba(30, 41, 80, 64),
    text: Rgba::rgb(20, 24, 36),
    sub: Rgba::rgb(93, 102, 122),
    faint: Rgba::rgb(107, 115, 134),
    muted: Rgba::rgb(58, 66, 84),
    rule: Rgba(15, 23, 42, 20),
    track: Rgba(15, 23, 42, 23),
    btn: Rgba(15, 23, 42, 15),
    btn_fg: Rgba::rgb(42, 49, 66),
    gear: Rgba::rgb(75, 84, 104),
    hover: Rgba(15, 23, 42, 12),
    green: Rgba::rgb(21, 128, 61),
    green_dot: Rgba::rgb(34, 197, 94),
    green_bg: Rgba(34, 197, 94, 36),
    footer: Rgba(15, 23, 42, 10),
    idle: Rgba::rgb(154, 161, 176),
    amber: Rgba::rgb(180, 83, 9),
    red: Rgba::rgb(220, 38, 38),
    primary: Rgba::rgb(20, 24, 36),
    primary_fg: Rgba::rgb(255, 255, 255),
    blue: Rgba::rgb(59, 130, 246),
    new_bg: Rgba(59, 130, 246, 36),
    new_fg: Rgba::rgb(37, 99, 235),
    cpu: Rgba::rgb(59, 130, 246),
    ram: Rgba::rgb(16, 185, 129),
    claude: Brand {
        accent: Rgba::rgb(201, 98, 63),
        tag_bg: Rgba(217, 119, 87, 41),
        tag_fg: Rgba::rgb(180, 83, 47),
    },
    kiro: Brand {
        accent: Rgba::rgb(124, 58, 237),
        tag_bg: Rgba(144, 70, 255, 36),
        tag_fg: Rgba::rgb(109, 40, 217),
    },
    codex: Brand {
        accent: Rgba::rgb(79, 98, 230),
        tag_bg: Rgba(79, 98, 230, 36),
        tag_fg: Rgba::rgb(67, 56, 202),
    },
    gemini: Brand {
        accent: Rgba::rgb(37, 99, 235),
        tag_bg: Rgba(49, 134, 255, 36),
        tag_fg: Rgba::rgb(29, 78, 216),
    },
    antigravity: Brand {
        accent: Rgba::rgb(0, 150, 80),
        tag_bg: Rgba(0, 185, 92, 36),
        tag_fg: Rgba::rgb(0, 120, 64),
    },
};

impl Palette {
    /// The palette for a preference; `system_dark` is the OS setting, when known.
    pub fn for_pref(pref: ThemePref, system_dark: Option<bool>) -> &'static Palette {
        match pref {
            ThemePref::Dark => &DARK,
            ThemePref::Light => &LIGHT,
            ThemePref::Auto if system_dark == Some(false) => &LIGHT,
            ThemePref::Auto => &DARK,
        }
    }

    pub fn brand(&self, id: ProviderId) -> Brand {
        match id {
            ProviderId::Claude => self.claude,
            ProviderId::Kiro => self.kiro,
            ProviderId::Codex => self.codex,
            ProviderId::Gemini => self.gemini,
            ProviderId::Antigravity => self.antigravity,
        }
    }

    /// Ring and bar colour by fill level: the accent, amber from 85 %, red from 95 %.
    pub fn level(&self, accent: Rgba, percentage: f64) -> Rgba {
        if percentage >= 95.0 {
            self.red
        } else if percentage >= 85.0 {
            self.amber
        } else {
            accent
        }
    }
}

/// Logical sizes (scaled by the DPI factor and the size setting at render time).
pub const EXPANDED_WIDTH: f32 = 320.0;
pub const RADIUS: f32 = 14.0;
pub const PILL_HEIGHT: f32 = 34.0;
pub const CARD_WIDTH: f32 = 250.0;
pub const MENU_WIDTH: f32 = 260.0;
pub const SETTINGS_WIDTH: f32 = 440.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_follows_the_system() {
        assert!(Palette::for_pref(ThemePref::Auto, None).dark);
        assert!(Palette::for_pref(ThemePref::Auto, Some(true)).dark);
        assert!(!Palette::for_pref(ThemePref::Auto, Some(false)).dark);
        assert!(!Palette::for_pref(ThemePref::Light, Some(true)).dark);
        assert!(Palette::for_pref(ThemePref::Dark, Some(false)).dark);
    }

    #[test]
    fn levels() {
        let a = DARK.claude.accent;
        assert_eq!(DARK.level(a, 68.0), a);
        assert_eq!(DARK.level(a, 88.0), DARK.amber);
        assert_eq!(DARK.level(a, 99.0), DARK.red);
    }
}
