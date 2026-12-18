//! Vector icons drawn in a unit square and scaled to the target rect.
//! Provider logos are in `logos.rs`.

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

use super::scene::{IconKind, Rect};
use super::theme::Rgba;

fn paint(color: Rgba) -> Paint<'static> {
    let mut p = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    p.set_color(color.to_skia());
    p
}

fn unit(rect: Rect) -> Transform {
    Transform::from_row(rect.w, 0.0, 0.0, rect.h, rect.x, rect.y)
}

fn fill(pm: &mut Pixmap, path: &Path, rect: Rect, color: Rgba) {
    pm.fill_path(path, &paint(color), FillRule::Winding, unit(rect), None);
}

fn sparkle() -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(0.5, 0.0);
    pb.quad_to(0.56, 0.44, 1.0, 0.5);
    pb.quad_to(0.56, 0.56, 0.5, 1.0);
    pb.quad_to(0.44, 0.56, 0.0, 0.5);
    pb.quad_to(0.44, 0.44, 0.5, 0.0);
    pb.close();
    pb.finish()
}

/// Line icons of the mockup, in a 24-unit box (Lucide-style paths), with their stroke width.
fn line_icon(kind: IconKind) -> Option<(&'static str, f32)> {
    Some(match kind {
        IconKind::Gear => (
            "M15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0zM19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z",
            2.0,
        ),
        IconKind::Minus => ("M5 12h14", 2.2),
        IconKind::ChevronDown => ("M6 9l6 6 6-6", 2.4),
        IconKind::Close => ("M6 6l12 12M18 6L6 18", 2.2),
        IconKind::Check => ("M20 6L9 17l-5-5", 2.6),
        IconKind::Folder => (
            "M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2.5h8.5A1.5 1.5 0 0 1 21 9v9.5a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5z",
            2.0,
        ),
        IconKind::Refresh => ("M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7", 2.0),
        IconKind::Power => ("M12 3v9M6.3 6.3a8 8 0 1 0 11.4 0", 2.0),
        IconKind::Sliders => (
            "M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M18 6a2 2 0 1 1-4 0a2 2 0 1 1 4 0M12 12a2 2 0 1 1-4 0a2 2 0 1 1 4 0M20 18a2 2 0 1 1-4 0a2 2 0 1 1 4 0",
            2.0,
        ),
        IconKind::Pill => ("M7 8h10a4 4 0 0 1 0 8H7a4 4 0 0 1 0-8z", 2.0),
        IconKind::EyeOff => (
            "M3 3l18 18M10.6 6.1A9.8 9.8 0 0 1 12 6c5 0 9 6 9 6a15 15 0 0 1-2.6 3.2M6.6 7.6C4.3 9.2 3 12 3 12s4 6 9 6a8.6 8.6 0 0 0 4.4-1.2",
            2.0,
        ),
        IconKind::ArrowUpRight => ("M7 17L17 7M8 7h9v9", 2.4),
        IconKind::ChevronRight => ("M9 6l6 6-6 6", 2.4),
        IconKind::Stop => (
            "M7.5 6h9A1.5 1.5 0 0 1 18 7.5v9a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 16.5v-9A1.5 1.5 0 0 1 7.5 6z",
            2.2,
        ),
        IconKind::Alert => ("M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18zM12 7.5v5.5M12 16.5v.01", 2.2),
        _ => return None,
    })
}

const LINE_ICONS: [IconKind; 15] = [
    IconKind::Gear,
    IconKind::Minus,
    IconKind::ChevronDown,
    IconKind::Close,
    IconKind::Check,
    IconKind::Folder,
    IconKind::Refresh,
    IconKind::Power,
    IconKind::Sliders,
    IconKind::Pill,
    IconKind::EyeOff,
    IconKind::ArrowUpRight,
    IconKind::ChevronRight,
    IconKind::Stop,
    IconKind::Alert,
];

fn parsed(kind: IconKind) -> Option<&'static Path> {
    static CACHE: std::sync::OnceLock<Vec<Option<Path>>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        LINE_ICONS
            .iter()
            .map(|k| line_icon(*k).and_then(|(d, _)| super::svgpath::parse(d)))
            .collect()
    });
    let i = LINE_ICONS.iter().position(|k| *k == kind)?;
    cache[i].as_ref()
}

fn arc_path(cx: f32, cy: f32, r: f32, start_deg: f32, end_deg: f32) -> Option<Path> {
    let steps = 24usize;
    let start = start_deg.to_radians();
    let end = end_deg.to_radians();
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = start + (end - start) * i as f32 / steps as f32;
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}

/// Draws the TG Monitor gauge-ring + AI sparkle mark in a 24×24 coordinate space.
/// When `monochrome` is `Some(c)`, all parts use `c` (for macOS template menu bar icons).
fn draw_app_logo(pm: &mut Pixmap, rect: Rect, spark_color: Rgba, monochrome: Option<Rgba>) {
    let ts = Transform::from_row(rect.w / 24.0, 0.0, 0.0, rect.h / 24.0, rect.x, rect.y);
    let stroke = Stroke {
        width: 2.7,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let segments: [(f32, f32, Rgba); 3] = [
        // Top-left terracotta-coral (Claude)
        (158.0, 254.0, Rgba::rgb(224, 138, 107)),
        // Top-right violet (Kiro)
        (286.0, 382.0, Rgba::rgb(165, 116, 255)),
        // Bottom sky blue (Codex / Gemini)
        (48.0, 132.0, Rgba::rgb(77, 152, 255)),
    ];
    for (s_deg, e_deg, c) in segments {
        if let Some(p) = arc_path(12.0, 12.0, 9.2, s_deg, e_deg) {
            pm.stroke_path(&p, &paint(monochrome.unwrap_or(c)), &stroke, ts, None);
        }
    }
    // Active emerald status dot on the upper-right rim
    let dot_a = (-42.0f32).to_radians();
    let (dx, dy) = (12.0 + 9.2 * dot_a.cos(), 12.0 + 9.2 * dot_a.sin());
    if let Some(dot) = PathBuilder::from_circle(dx, dy, 2.3) {
        let dot_color = monochrome.unwrap_or(Rgba::rgb(74, 222, 128));
        pm.fill_path(&dot, &paint(dot_color), FillRule::Winding, ts, None);
    }
    // Center 4-pointed AI sparkle
    if let Some(p) = sparkle() {
        let inset = 0.27;
        let inner = Rect::new(
            rect.x + rect.w * inset,
            rect.y + rect.h * inset,
            rect.w * (1.0 - 2.0 * inset),
            rect.h * (1.0 - 2.0 * inset),
        );
        fill(pm, &p, inner, monochrome.unwrap_or(spark_color));
    }
}

pub fn draw(pm: &mut Pixmap, kind: IconKind, rect: Rect, color: Rgba) {
    match kind {
        IconKind::AppLogo => draw_app_logo(pm, rect, color, None),
        IconKind::Provider(id) => super::logos::draw(pm, id, rect),
        _ => {
            let (Some(path), Some((_, width))) = (parsed(kind), line_icon(kind)) else {
                return;
            };
            let s = Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            let ts = Transform::from_row(rect.w / 24.0, 0.0, 0.0, rect.h / 24.0, rect.x, rect.y);
            pm.stroke_path(path, &paint(color), &s, ts, None);
        }
    }
}

/// Straight-alpha RGBA bytes of the app icon for the tray / menu bar.
/// With `template`, it is black-on-transparent (macOS template image).
pub fn tray_icon_rgba(size: u32, template: bool) -> Vec<u8> {
    let Some(mut pm) = Pixmap::new(size, size) else {
        return vec![0; (size * size * 4) as usize];
    };
    let s = size as f32;
    let rect = Rect::new(s * 0.06, s * 0.06, s * 0.88, s * 0.88);
    if template {
        draw_app_logo(&mut pm, rect, Rgba::rgb(0, 0, 0), Some(Rgba::rgb(0, 0, 0)));
    } else {
        draw_app_logo(&mut pm, rect, Rgba::rgb(238, 241, 248), None);
    }
    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::state::ProviderId;

    #[test]
    fn every_icon_draws_something() {
        let kinds = [
            IconKind::AppLogo,
            IconKind::Provider(ProviderId::Claude),
            IconKind::Provider(ProviderId::Kiro),
            IconKind::Provider(ProviderId::Codex),
            IconKind::Provider(ProviderId::Gemini),
        ];
        for k in kinds.into_iter().chain(LINE_ICONS) {
            let mut pm = Pixmap::new(32, 32).unwrap();
            draw(&mut pm, k, Rect::new(2.0, 2.0, 28.0, 28.0), Rgba::rgb(255, 255, 255));
            assert!(pm.pixels().iter().any(|p| p.alpha() > 128), "{k:?} drew nothing");
        }
    }

    #[test]
    fn tray_icon_has_alpha() {
        let rgba = tray_icon_rgba(32, true);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(rgba.chunks(4).any(|p| p[3] > 200));
        assert!(rgba.chunks(4).any(|p| p[3] == 0));
    }
}
