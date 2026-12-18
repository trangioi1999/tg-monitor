//! Display lists: what to draw, in logical pixels, plus the clickable regions.
//! Layout code (`widget`, `menu`, `settings`) builds them with `Canvas`. It is pure and
//! deterministic, so layout and hit-testing are unit-tested without a window.

use super::theme::{Palette, Rgba};
use crate::core::config::{CollapseTo, FooterMode, ThemePref};
use crate::core::state::ProviderId;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

/// Font face: the UI font in three weights, or the monospace font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    AppLogo,
    Provider(ProviderId),
    Gear,
    Minus,
    ChevronDown,
    Close,
    Check,
    Folder,
    Refresh,
    Power,
    Sliders,
    Pill,
    EyeOff,
    ArrowUpRight,
    ChevronRight,
    Stop,
    Alert,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Fill {
        rect: Rect,
        radius: f32,
        color: Rgba,
    },
    /// A fill with its own radius per corner: top-left, top-right, bottom-right, bottom-left.
    FillCorners {
        rect: Rect,
        radii: [f32; 4],
        color: Rgba,
    },
    Stroke {
        rect: Rect,
        radius: f32,
        color: Rgba,
        width: f32,
    },
    /// A soft drop shadow under a rounded rectangle.
    Shadow {
        rect: Rect,
        radius: f32,
        color: Rgba,
        blur: f32,
        dy: f32,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        color: Rgba,
    },
    Dot {
        cx: f32,
        cy: f32,
        r: f32,
        color: Rgba,
    },
    /// A progress ring: a full track circle and an arc from 12 o'clock, clockwise.
    Ring {
        cx: f32,
        cy: f32,
        r: f32,
        width: f32,
        fraction: f32,
        color: Rgba,
        track: Rgba,
        /// The track is drawn dashed (nothing known yet).
        dashed: bool,
    },
    Text {
        x: f32,
        baseline: f32,
        size: f32,
        weight: Weight,
        color: Rgba,
        text: String,
        align: Align,
        max_width: Option<f32>,
    },
    Icon {
        kind: IconKind,
        rect: Rect,
        color: Rgba,
    },
}

/// Index into `core::config::SIZES`.
pub type SizeIndex = u8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Agents,
}

/// Interactive regions. In the widget, anything else is a drag handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    // Widget
    Settings,
    Minimize,
    Expand,
    /// The setup button on a provider's row (Connect, Sign in, …).
    Setup(ProviderId),
    /// "2 sessions running ›": shows or hides the provider's session list.
    Sessions(ProviderId),
    /// A session line (by PID). Hovering it shows its buttons.
    SessionRow(u32),
    SessionFolder(u32),
    /// Asks to stop a session: the line turns into a confirmation.
    SessionStop(u32),
    /// The confirmation's "Stop session" (and a failed stop's "Retry").
    SessionConfirm(u32),
    SessionCancel,
    /// A session's context ring: hover shows its card, a click keeps it open.
    SessionContext(u32),
    // Shared by the gear menu and the Settings window
    Size(SizeIndex),
    ToggleTopmost,
    // Gear menu
    Collapse,
    Refresh,
    OpenSettings,
    OpenDataFolder,
    HideWidget,
    Quit,
    // Settings window
    Close,
    Tab(SettingsTab),
    Theme(ThemePref),
    Footer(FooterMode),
    CollapseTo(CollapseTo),
    PillProvider,
    ToggleClickThrough,
    ToggleLaunchAtLogin,
    ScanInterval,
    UsageInterval,
    AgentAction(ProviderId),
    AgentShow(ProviderId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
    pub hits: Vec<(Rect, Hit)>,
}

impl Scene {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    pub fn hit_rect(&self, hit: Hit) -> Option<Rect> {
        self.hits.iter().find(|(_, h)| *h == hit).map(|(r, _)| *r)
    }

    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(|i| match i {
            Item::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }
}

/// Text width in logical pixels. Layout measures text so that it adapts to
/// whichever system font is in use (Segoe UI, SF Pro, Helvetica, …).
pub trait Measure {
    fn width(&self, text: &str, size: f32, weight: Weight) -> f32;

    /// Greedy word wrap into lines no wider than `max_width`.
    fn wrap(&self, text: &str, size: f32, weight: Weight, max_width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in text.split_whitespace() {
            let candidate = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && self.width(&candidate, size, weight) > max_width {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = candidate;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        lines
    }
}

/// A font-independent estimate, used in tests and when no font could be loaded.
pub struct ApproxMeasure;

impl Measure for ApproxMeasure {
    fn width(&self, text: &str, size: f32, weight: Weight) -> f32 {
        let k = match weight {
            Weight::Regular => 0.54,
            Weight::Semibold => 0.57,
            Weight::Bold => 0.59,
            Weight::Mono => 0.6,
        };
        text.chars().count() as f32 * size * k
    }
}

/// Space around a panel for its drop shadow. macOS draws window shadows itself.
pub const fn shadow_margin() -> f32 {
    if cfg!(target_os = "macos") { 0.0 } else { 10.0 }
}

/// A display list under construction.
pub struct Canvas<'a> {
    pub items: Vec<Item>,
    pub hits: Vec<(Rect, Hit)>,
    pub pal: &'a Palette,
    pub m: &'a dyn Measure,
    pub hover: Option<Hit>,
}

impl<'a> Canvas<'a> {
    pub fn new(pal: &'a Palette, m: &'a dyn Measure, hover: Option<Hit>) -> Canvas<'a> {
        Canvas {
            items: Vec::with_capacity(96),
            hits: Vec::with_capacity(16),
            pal,
            m,
            hover,
        }
    }

    pub fn hovered(&self, hit: Hit) -> bool {
        self.hover == Some(hit)
    }

    pub fn hit(&mut self, rect: Rect, hit: Hit) {
        self.hits.push((rect, hit));
    }

    pub fn fill(&mut self, rect: Rect, radius: f32, color: Rgba) {
        self.items.push(Item::Fill { rect, radius, color });
    }

    pub fn fill_corners(&mut self, rect: Rect, radii: [f32; 4], color: Rgba) {
        self.items.push(Item::FillCorners { rect, radii, color });
    }

    pub fn stroke(&mut self, rect: Rect, radius: f32, color: Rgba, width: f32) {
        self.items.push(Item::Stroke {
            rect,
            radius,
            color,
            width,
        });
    }

    /// A 1 px horizontal rule.
    pub fn rule(&mut self, x0: f32, x1: f32, y: f32) {
        let color = self.pal.rule;
        self.items.push(Item::Line {
            x0,
            y0: y,
            x1,
            y1: y,
            width: 1.0,
            color,
        });
    }

    pub fn vline(&mut self, x: f32, y0: f32, y1: f32, color: Rgba) {
        self.items.push(Item::Line {
            x0: x,
            y0,
            x1: x,
            y1,
            width: 1.0,
            color,
        });
    }

    pub fn dot(&mut self, cx: f32, cy: f32, r: f32, color: Rgba) {
        self.items.push(Item::Dot { cx, cy, r, color });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self,
        x: f32,
        baseline: f32,
        size: f32,
        weight: Weight,
        color: Rgba,
        s: impl Into<String>,
        align: Align,
    ) {
        self.items.push(Item::Text {
            x,
            baseline,
            size,
            weight,
            color,
            text: s.into(),
            align,
            max_width: None,
        });
    }

    /// Left-aligned text shortened with an ellipsis to fit `max_width`.
    #[allow(clippy::too_many_arguments)]
    pub fn text_fit(
        &mut self,
        x: f32,
        baseline: f32,
        size: f32,
        weight: Weight,
        color: Rgba,
        s: impl Into<String>,
        max_width: f32,
    ) {
        self.items.push(Item::Text {
            x,
            baseline,
            size,
            weight,
            color,
            text: s.into(),
            align: Align::Left,
            max_width: Some(max_width.max(0.0)),
        });
    }

    pub fn width(&self, s: &str, size: f32, weight: Weight) -> f32 {
        self.m.width(s, size, weight)
    }

    pub fn icon(&mut self, kind: IconKind, rect: Rect, color: Rgba) {
        self.items.push(Item::Icon { kind, rect, color });
    }

    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, fraction: f32, color: Rgba) {
        let track = self.pal.track;
        self.items.push(Item::Ring {
            cx,
            cy,
            r,
            width,
            fraction,
            color,
            track,
            dashed: false,
        });
    }

    /// An empty ring with a dashed track: "no data yet".
    pub fn dashed_ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: Rgba) {
        self.items.push(Item::Ring {
            cx,
            cy,
            r,
            width,
            fraction: 0.0,
            color,
            track: color,
            dashed: true,
        });
    }

    /// A rounded bar: track plus fill.
    pub fn bar(&mut self, rect: Rect, fraction: f32, color: Rgba) {
        let r = rect.h / 2.0;
        let track = self.pal.track;
        self.fill(rect, r, track);
        if fraction > 0.0 {
            let w = (rect.w * fraction.min(1.0)).max(rect.h);
            self.fill(Rect { w, ..rect }, r, color);
        }
    }

    /// The panel: shadow (where the OS does not draw one), fill and hairline border.
    pub fn panel(&mut self, rect: Rect, radius: f32) {
        let pal = self.pal;
        if shadow_margin() > 0.0 {
            self.items.push(Item::Shadow {
                rect,
                radius,
                color: pal.shadow,
                blur: shadow_margin() - 2.0,
                dy: 2.0,
            });
        }
        self.fill(rect, radius, pal.panel);
        self.stroke(rect, radius, pal.border, 1.0);
    }

    /// A card floating over the panel: its own soft shadow, fill and border.
    pub fn floating_card(&mut self, rect: Rect, radius: f32) {
        let pal = self.pal;
        self.items.push(Item::Shadow {
            rect,
            radius,
            color: pal.shadow,
            blur: 10.0,
            dy: 3.0,
        });
        self.fill(rect, radius, pal.panel);
        self.stroke(rect, radius, pal.border, 1.0);
    }

    /// A small square icon button (28 px in the mockup). `filled` gives it a background.
    pub fn icon_button(&mut self, rect: Rect, icon: IconKind, icon_size: f32, color: Rgba, filled: bool, hit: Hit) {
        let bg = if filled {
            Some(self.pal.btn)
        } else if self.hovered(hit) {
            Some(self.pal.hover)
        } else {
            None
        };
        if let Some(bg) = bg {
            self.fill(rect, 7.0, bg);
        }
        if filled && self.hovered(hit) {
            let h = self.pal.hover;
            self.fill(rect, 7.0, h);
        }
        let (cx, cy) = rect.center();
        self.icon(
            icon,
            Rect::new(cx - icon_size / 2.0, cy - icon_size / 2.0, icon_size, icon_size),
            color,
        );
        self.hit(rect, hit);
    }

    /// A small uppercase-ish tag ("MAX", "PRO", "NEW").
    pub fn tag(&mut self, x: f32, cy: f32, label: &str, bg: Rgba, fg: Rgba, size: f32) -> f32 {
        let w = self.width(label, size, Weight::Semibold) + 10.0;
        let h = size + 5.0;
        self.fill(Rect::new(x, cy - h / 2.0, w, h), 4.0, bg);
        self.text(
            x + 5.0,
            cy + size * 0.36,
            size,
            Weight::Semibold,
            fg,
            label,
            Align::Left,
        );
        w
    }

    /// An iOS-style switch, 34×20.
    pub fn switch(&mut self, x: f32, y: f32, on: bool, enabled: bool, hit: Option<Hit>) -> Rect {
        let rect = Rect::new(x, y, 34.0, 20.0);
        let mut bg = if on { self.pal.blue } else { self.pal.track };
        if !enabled {
            bg = bg.with_alpha(bg.3 / 2);
        }
        self.fill(rect, 10.0, bg);
        let knob_x = if on { x + 24.0 } else { x + 10.0 };
        let knob = Rgba(255, 255, 255, if enabled { 255 } else { 235 });
        self.dot(knob_x, y + 10.0, 8.0, knob);
        if let Some(hit) = hit {
            self.hit(rect, hit);
        }
        rect
    }

    /// Width of a segmented control with these options.
    pub fn segmented_width(&self, options: &[(&str, Hit)], selected: usize) -> f32 {
        let widths: f32 = options
            .iter()
            .enumerate()
            .map(|(i, (label, _))| {
                let w = if i == selected {
                    Weight::Semibold
                } else {
                    Weight::Regular
                };
                self.width(label, 11.5, w) + 22.0
            })
            .sum();
        widths + 2.0 * (options.len() as f32 - 1.0) + 4.0
    }

    /// Width of a drop-down button with this value.
    pub fn select_width(&self, value: &str, icon: bool) -> f32 {
        10.0 + if icon { 21.0 } else { 0.0 } + self.width(value, 12.0, Weight::Regular) + 7.0 + 12.0 + 9.0
    }

    /// Width of a text button with this label.
    pub fn text_button_width(&self, label: &str, trailing: bool, primary: bool) -> f32 {
        let weight = if primary { Weight::Semibold } else { Weight::Regular };
        self.width(label, 12.0, weight) + 23.0 + if trailing { 15.0 } else { 0.0 }
    }

    /// A segmented control. Returns its rectangle; `right` is its right edge.
    pub fn segmented(&mut self, right: f32, cy: f32, options: &[(&str, Hit)], selected: usize) -> Rect {
        let size = 11.5;
        let widths: Vec<f32> = options
            .iter()
            .enumerate()
            .map(|(i, (label, _))| {
                let w = if i == selected {
                    Weight::Semibold
                } else {
                    Weight::Regular
                };
                self.width(label, size, w) + 22.0
            })
            .collect();
        let total = self.segmented_width(options, selected);
        let outer = Rect::new(right - total, cy - 14.0, total, 28.0);
        let btn = self.pal.btn;
        self.fill(outer, 8.0, btn);
        let mut x = outer.x + 2.0;
        for (i, ((label, hit), w)) in options.iter().zip(&widths).enumerate() {
            let r = Rect::new(x, outer.y + 2.0, *w, 24.0);
            if i == selected {
                let p = self.pal.primary;
                self.fill(r, 6.0, p);
                let fg = self.pal.primary_fg;
                self.text(
                    r.x + w / 2.0,
                    r.y + 16.0,
                    size,
                    Weight::Semibold,
                    fg,
                    *label,
                    Align::Center,
                );
            } else {
                if self.hovered(*hit) {
                    let h = self.pal.hover;
                    self.fill(r, 6.0, h);
                }
                let fg = self.pal.muted;
                self.text(
                    r.x + w / 2.0,
                    r.y + 16.0,
                    size,
                    Weight::Regular,
                    fg,
                    *label,
                    Align::Center,
                );
            }
            self.hit(r, *hit);
            x += w + 2.0;
        }
        outer
    }

    /// A drop-down button: optional leading icon, value, chevron. `right` is its right edge.
    pub fn select(&mut self, right: f32, cy: f32, value: &str, icon: Option<IconKind>, hit: Hit) -> Rect {
        let size = 12.0;
        let icon_w = if icon.is_some() { 21.0 } else { 0.0 };
        let w = self.select_width(value, icon.is_some());
        let r = Rect::new(right - w, cy - 14.0, w, 28.0);
        let pal = self.pal;
        self.fill(r, 8.0, pal.btn);
        if self.hovered(hit) {
            self.fill(r, 8.0, pal.hover);
        }
        self.stroke(r, 8.0, pal.border, 1.0);
        let mut x = r.x + 10.0;
        if let Some(icon) = icon {
            self.icon(icon, Rect::new(x, cy - 7.0, 14.0, 14.0), pal.text);
            x += icon_w;
        }
        self.text(x, cy + 4.3, size, Weight::Regular, pal.text, value, Align::Left);
        self.icon(
            IconKind::ChevronDown,
            Rect::new(r.right() - 21.0, cy - 6.0, 12.0, 12.0),
            pal.sub,
        );
        self.hit(r, hit);
        r
    }

    /// A text button, filled (primary) or outlined. `right` is its right edge.
    #[allow(clippy::too_many_arguments)]
    pub fn text_button(
        &mut self,
        right: f32,
        y: f32,
        label: &str,
        trailing: Option<IconKind>,
        primary: bool,
        hit: Hit,
    ) -> Rect {
        let size = 12.0;
        let weight = if primary { Weight::Semibold } else { Weight::Regular };
        let w = self.text_button_width(label, trailing.is_some(), primary);
        let r = Rect::new(right - w, y, w, 28.0);
        let pal = self.pal;
        let fg = if primary {
            self.fill(r, 8.0, pal.primary);
            pal.primary_fg
        } else {
            self.stroke(r, 8.0, pal.border, 1.0);
            pal.text
        };
        if self.hovered(hit) {
            self.fill(r, 8.0, pal.hover);
        }
        self.text(r.x + 11.5, y + 18.3, size, weight, fg, label, Align::Left);
        if let Some(icon) = trailing {
            let x = r.x + 11.5 + self.width(label, size, weight) + 4.0;
            self.icon(icon, Rect::new(x, y + 8.5, 11.0, 11.0), fg);
        }
        self.hit(r, hit);
        r
    }

    pub fn finish(self, width: f32, height: f32) -> Scene {
        Scene {
            width,
            height,
            items: self.items,
            hits: self.hits,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    #[test]
    fn wraps_words() {
        let m = ApproxMeasure;
        let lines = m.wrap("one two three four five six", 10.0, Weight::Regular, 60.0);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| m.width(l, 10.0, Weight::Regular) <= 60.0));
        assert_eq!(lines.join(" "), "one two three four five six");
        assert!(m.wrap("", 10.0, Weight::Regular, 60.0).is_empty());
    }

    #[test]
    fn controls_register_hits() {
        let mut c = Canvas::new(&DARK, &ApproxMeasure, None);
        let seg = c.segmented(
            300.0,
            50.0,
            &[
                ("Auto", Hit::Theme(ThemePref::Auto)),
                ("Dark", Hit::Theme(ThemePref::Dark)),
            ],
            0,
        );
        assert!((seg.right() - 300.0).abs() < 0.01);
        c.switch(10.0, 10.0, true, true, Some(Hit::ToggleTopmost));
        let s = c.finish(320.0, 100.0);
        assert_eq!(s.hit_test(20.0, 20.0), Some(Hit::ToggleTopmost));
        let dark = s.hit_rect(Hit::Theme(ThemePref::Dark)).expect("Dark option");
        assert!(dark.right() <= 300.0 && dark.right() > 290.0);
        let (cx, cy) = dark.center();
        assert_eq!(s.hit_test(cx, cy), Some(Hit::Theme(ThemePref::Dark)));
    }
}
