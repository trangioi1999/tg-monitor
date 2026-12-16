//! Vector icons drawn in a unit square and scaled to the target rect.
//! Provider marks are simplified, original glyphs used only to identify each tool.

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

use super::scene::{IconKind, Rect};
use super::theme::{self, Rgba};
use crate::core::state::ProviderId;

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

fn stroke(pm: &mut Pixmap, path: &Path, rect: Rect, color: Rgba, width: f32) {
    let s = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pm.stroke_path(path, &paint(color), &s, unit(rect), None);
}

fn fill(pm: &mut Pixmap, path: &Path, rect: Rect, color: Rgba) {
    pm.fill_path(path, &paint(color), FillRule::Winding, unit(rect), None);
}

fn polyline(points: &[(f32, f32)]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let (first, rest) = points.split_first()?;
    pb.move_to(first.0, first.1);
    for p in rest {
        pb.line_to(p.0, p.1);
    }
    pb.finish()
}

fn circle(cx: f32, cy: f32, r: f32) -> Option<Path> {
    PathBuilder::from_circle(cx, cy, r)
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

fn burst() -> Option<Path> {
    let mut pb = PathBuilder::new();
    for i in 0..12 {
        let a = (i as f32 * 30.0 + 8.0).to_radians();
        let outer = if i % 2 == 0 { 0.47 } else { 0.40 };
        pb.move_to(0.5 + a.cos() * 0.1, 0.5 + a.sin() * 0.1);
        pb.line_to(0.5 + a.cos() * outer, 0.5 + a.sin() * outer);
    }
    pb.finish()
}

fn ghost() -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(0.18, 0.92);
    pb.line_to(0.18, 0.46);
    pb.cubic_to(0.18, 0.2, 0.33, 0.06, 0.5, 0.06);
    pb.cubic_to(0.67, 0.06, 0.82, 0.2, 0.82, 0.46);
    pb.line_to(0.82, 0.92);
    pb.line_to(0.71, 0.83);
    pb.line_to(0.61, 0.92);
    pb.line_to(0.5, 0.83);
    pb.line_to(0.39, 0.92);
    pb.line_to(0.29, 0.83);
    pb.close();
    pb.finish()
}

fn hexagon() -> Option<Path> {
    let pts: Vec<(f32, f32)> = (0..=6)
        .map(|k| {
            let a = (30.0 + 60.0 * k as f32).to_radians();
            (0.5 + 0.4 * a.cos(), 0.5 + 0.4 * a.sin())
        })
        .collect();
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for q in &pts[1..] {
        pb.line_to(q.0, q.1);
    }
    pb.close();
    pb.finish()
}

pub fn draw(pm: &mut Pixmap, kind: IconKind, rect: Rect, color: Rgba) {
    let r = rect;
    match kind {
        IconKind::AppLogo => {
            if let Some(p) = sparkle() {
                fill(pm, &p, r, color);
            }
        }
        IconKind::Provider(ProviderId::Claude) => {
            if let Some(p) = burst() {
                stroke(pm, &p, r, color, 0.1);
            }
        }
        IconKind::Provider(ProviderId::Kiro) => {
            if let Some(p) = ghost() {
                fill(pm, &p, r, color);
            }
            let eye = theme::BACKGROUND.with_alpha(255);
            for cx in [0.4, 0.6] {
                if let Some(p) = circle(cx, 0.44, 0.065) {
                    fill(pm, &p, r, eye);
                }
            }
        }
        IconKind::Provider(ProviderId::Codex) => {
            if let Some(p) = hexagon() {
                stroke(pm, &p, r, color, 0.11);
            }
            if let Some(p) = polyline(&[(0.38, 0.4), (0.48, 0.5), (0.38, 0.6)]) {
                stroke(pm, &p, r, color, 0.08);
            }
        }
        IconKind::Provider(ProviderId::Gemini) => {
            if let Some(p) = sparkle() {
                fill(pm, &p, r, color);
            }
        }
        IconKind::Gear => {
            if let Some(p) = circle(0.5, 0.5, 0.27) {
                stroke(pm, &p, r, color, 0.1);
            }
            if let Some(p) = circle(0.5, 0.5, 0.09) {
                stroke(pm, &p, r, color, 0.08);
            }
            let mut pb = PathBuilder::new();
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                pb.move_to(0.5 + a.cos() * 0.33, 0.5 + a.sin() * 0.33);
                pb.line_to(0.5 + a.cos() * 0.45, 0.5 + a.sin() * 0.45);
            }
            if let Some(p) = pb.finish() {
                stroke(pm, &p, r, color, 0.12);
            }
        }
        IconKind::Minus => {
            if let Some(p) = polyline(&[(0.2, 0.5), (0.8, 0.5)]) {
                stroke(pm, &p, r, color, 0.09);
            }
        }
        IconKind::Close => {
            let mut pb = PathBuilder::new();
            pb.move_to(0.24, 0.24);
            pb.line_to(0.76, 0.76);
            pb.move_to(0.76, 0.24);
            pb.line_to(0.24, 0.76);
            if let Some(p) = pb.finish() {
                stroke(pm, &p, r, color, 0.09);
            }
        }
        IconKind::ChevronDown => {
            if let Some(p) = polyline(&[(0.25, 0.4), (0.5, 0.65), (0.75, 0.4)]) {
                stroke(pm, &p, r, color, 0.1);
            }
        }
        IconKind::ChevronRight => {
            if let Some(p) = polyline(&[(0.4, 0.25), (0.65, 0.5), (0.4, 0.75)]) {
                stroke(pm, &p, r, color, 0.1);
            }
        }
        IconKind::Chip => {
            let mut pb = PathBuilder::new();
            pb.push_rect(tiny_skia::Rect::from_xywh(0.22, 0.22, 0.56, 0.56).expect("rect"));
            pb.push_rect(tiny_skia::Rect::from_xywh(0.38, 0.38, 0.24, 0.24).expect("rect"));
            for t in [0.36, 0.5, 0.64] {
                pb.move_to(t, 0.06);
                pb.line_to(t, 0.22);
                pb.move_to(t, 0.78);
                pb.line_to(t, 0.94);
                pb.move_to(0.06, t);
                pb.line_to(0.22, t);
                pb.move_to(0.78, t);
                pb.line_to(0.94, t);
            }
            if let Some(p) = pb.finish() {
                stroke(pm, &p, r, color, 0.075);
            }
        }
        IconKind::Pulse => {
            if let Some(p) = polyline(&[
                (0.04, 0.55),
                (0.28, 0.55),
                (0.38, 0.25),
                (0.56, 0.85),
                (0.66, 0.5),
                (0.96, 0.5),
            ]) {
                stroke(pm, &p, r, color, 0.085);
            }
        }
        IconKind::Clock => {
            if let Some(p) = circle(0.5, 0.5, 0.42) {
                stroke(pm, &p, r, color, 0.09);
            }
            if let Some(p) = polyline(&[(0.5, 0.24), (0.5, 0.5), (0.68, 0.62)]) {
                stroke(pm, &p, r, color, 0.09);
            }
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
    let color = if template {
        Rgba::rgb(0, 0, 0)
    } else {
        theme::CLAUDE_LIGHT
    };
    draw(
        &mut pm,
        IconKind::AppLogo,
        Rect::new(s * 0.06, s * 0.06, s * 0.88, s * 0.88),
        color,
    );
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

    #[test]
    fn every_icon_draws_something() {
        let kinds = [
            IconKind::AppLogo,
            IconKind::Provider(ProviderId::Claude),
            IconKind::Provider(ProviderId::Kiro),
            IconKind::Provider(ProviderId::Codex),
            IconKind::Provider(ProviderId::Gemini),
            IconKind::Gear,
            IconKind::Minus,
            IconKind::Close,
            IconKind::ChevronDown,
            IconKind::ChevronRight,
            IconKind::Chip,
            IconKind::Pulse,
            IconKind::Clock,
        ];
        for k in kinds {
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
