//! Colours and metrics from the AI Monitor mockups.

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

/// Window background: dark navy with subtle transparency.
pub const BACKGROUND: Rgba = Rgba(22, 27, 44, 238);
pub const BORDER: Rgba = Rgba(255, 255, 255, 30);
pub const DIVIDER: Rgba = Rgba(255, 255, 255, 22);
pub const TEXT: Rgba = Rgba::rgb(240, 243, 250);
pub const TEXT_DIM: Rgba = Rgba::rgb(160, 168, 186);
pub const TEXT_FAINT: Rgba = Rgba::rgb(118, 126, 146);
pub const ACTIVE: Rgba = Rgba::rgb(74, 222, 128);
pub const IDLE: Rgba = Rgba::rgb(128, 135, 152);
pub const WARNING: Rgba = Rgba::rgb(251, 191, 36);
pub const DANGER: Rgba = Rgba::rgb(248, 113, 113);
pub const TRACK: Rgba = Rgba(255, 255, 255, 30);
pub const HOVER: Rgba = Rgba(255, 255, 255, 26);
pub const CHIP: Rgba = Rgba(255, 255, 255, 22);

// Brand colours (bars and accents use a slightly lighter tone on the dark background).
pub const CLAUDE: Rgba = Rgba::rgb(217, 119, 87);
pub const KIRO: Rgba = Rgba::rgb(157, 100, 255);
pub const CODEX: Rgba = Rgba::rgb(122, 157, 255);
pub const GEMINI: Rgba = Rgba::rgb(49, 134, 255);
pub const LOGO: Rgba = Rgba::rgb(236, 240, 250);

/// Logical sizes (scaled by the DPI factor at render time).
pub const EXPANDED_WIDTH: f32 = 296.0;
pub const COMPACT_MIN_WIDTH: f32 = 120.0;
pub const COMPACT_HEIGHT: f32 = 32.0;
pub const RADIUS: f32 = 12.0;

/// Bar colour by fill level: the provider accent, amber when high, red at the limit.
pub fn bar_color(accent: Rgba, percentage: f64) -> Rgba {
    if percentage >= 95.0 {
        DANGER
    } else if percentage >= 85.0 {
        WARNING
    } else {
        accent
    }
}
