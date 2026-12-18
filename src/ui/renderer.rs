//! Rasterizes a `Scene` into a premultiplied RGBA pixmap at a given scale factor.
//! The pixmap is reused between frames when the size does not change.

use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform};

use super::icons;
use super::scene::{Item, Rect, Scene};
use super::text::TextEngine;

pub struct Renderer {
    pixmap: Option<Pixmap>,
    pub frames: u64,
}

pub fn rounded_rect(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    rounded_rect_corners(r, [radius; 4])
}

/// Radii: top-left, top-right, bottom-right, bottom-left.
pub fn rounded_rect_corners(r: Rect, radii: [f32; 4]) -> Option<tiny_skia::Path> {
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let [tl, tr, br, bl] = radii.map(|v| v.min(w / 2.0).min(h / 2.0).max(0.0));
    const K: f32 = 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    pb.cubic_to(x + w - tr + K * tr, y, x + w, y + tr - K * tr, x + w, y + tr);
    pb.line_to(x + w, y + h - br);
    pb.cubic_to(
        x + w,
        y + h - br + K * br,
        x + w - br + K * br,
        y + h,
        x + w - br,
        y + h,
    );
    pb.line_to(x + bl, y + h);
    pb.cubic_to(x + bl - K * bl, y + h, x, y + h - bl + K * bl, x, y + h - bl);
    pb.line_to(x, y + tl);
    pb.cubic_to(x, y + tl - K * tl, x + tl - K * tl, y, x + tl, y);
    pb.close();
    pb.finish()
}

/// An arc from 12 o'clock, clockwise, as a polyline fine enough for any widget size.
fn arc(cx: f32, cy: f32, r: f32, fraction: f32) -> Option<tiny_skia::Path> {
    let steps = ((fraction * 96.0).ceil() as usize).max(2);
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * fraction * i as f32 / steps as f32;
        let (px, py) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    pb.finish()
}

fn paint(color: super::theme::Rgba) -> Paint<'static> {
    let mut p = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    p.set_color(color.to_skia());
    p
}

/// Pixel size of a scene at `scale`.
pub fn pixel_size(scene: &Scene, scale: f32) -> (u32, u32) {
    (
        (scene.width * scale).round().max(1.0) as u32,
        (scene.height * scale).round().max(1.0) as u32,
    )
}

impl Renderer {
    pub fn new() -> Renderer {
        Renderer {
            pixmap: None,
            frames: 0,
        }
    }

    pub fn render(&mut self, scene: &Scene, scale: f32, text: &mut TextEngine) -> &Pixmap {
        let (w, h) = pixel_size(scene, scale);
        if self
            .pixmap
            .as_ref()
            .is_some_and(|pm| pm.width() == w && pm.height() == h)
        {
            if let Some(pm) = self.pixmap.as_mut() {
                pm.fill(tiny_skia::Color::TRANSPARENT);
            }
        } else {
            self.pixmap = Some(Pixmap::new(w, h).expect("non-zero pixmap"));
        }
        let pm = self.pixmap.as_mut().expect("pixmap");
        let t = Transform::from_scale(scale, scale);
        for item in &scene.items {
            match item {
                Item::Fill { rect, radius, color } => {
                    if let Some(p) = rounded_rect(*rect, *radius) {
                        pm.fill_path(&p, &paint(*color), FillRule::Winding, t, None);
                    }
                }
                Item::FillCorners { rect, radii, color } => {
                    if let Some(p) = rounded_rect_corners(*rect, *radii) {
                        pm.fill_path(&p, &paint(*color), FillRule::Winding, t, None);
                    }
                }
                Item::Shadow {
                    rect,
                    radius,
                    color,
                    blur,
                    dy,
                } => {
                    // A cheap blur: stacked, slightly larger translucent rounded rects.
                    const LAYERS: usize = 8;
                    for i in 0..LAYERS {
                        let k = i as f32 / LAYERS as f32;
                        let grow = blur * (1.0 - k);
                        let r = Rect::new(
                            rect.x - grow,
                            rect.y - grow + dy,
                            rect.w + 2.0 * grow,
                            rect.h + 2.0 * grow,
                        );
                        let a = (color.3 as f32 / LAYERS as f32 * (0.35 + k)).round() as u8;
                        if let Some(p) = rounded_rect(r, radius + grow) {
                            pm.fill_path(&p, &paint(color.with_alpha(a)), FillRule::Winding, t, None);
                        }
                    }
                }
                Item::Ring {
                    cx,
                    cy,
                    r,
                    width,
                    fraction,
                    color,
                    track,
                    dashed,
                } => {
                    let s = Stroke {
                        width: *width,
                        line_cap: LineCap::Round,
                        ..Stroke::default()
                    };
                    let track_stroke = if *dashed {
                        // Twelve dashes around the circle.
                        let step = std::f32::consts::TAU * r / 12.0;
                        Stroke {
                            line_cap: LineCap::Butt,
                            dash: StrokeDash::new(vec![step * 0.55, step * 0.45], 0.0),
                            ..s.clone()
                        }
                    } else {
                        s.clone()
                    };
                    if let Some(p) = PathBuilder::from_circle(*cx, *cy, *r) {
                        pm.stroke_path(&p, &paint(*track), &track_stroke, t, None);
                    }
                    let f = fraction.clamp(0.0, 1.0);
                    if f > 0.0
                        && let Some(p) = arc(*cx, *cy, *r, f)
                    {
                        pm.stroke_path(&p, &paint(*color), &s, t, None);
                    }
                }
                Item::Stroke {
                    rect,
                    radius,
                    color,
                    width,
                } => {
                    // Inset by half the stroke so the border stays inside the window.
                    let inset = width / 2.0;
                    let r = Rect::new(
                        rect.x + inset,
                        rect.y + inset,
                        rect.w - 2.0 * inset,
                        rect.h - 2.0 * inset,
                    );
                    if let Some(p) = rounded_rect(r, radius - inset) {
                        let s = Stroke {
                            width: *width,
                            ..Stroke::default()
                        };
                        pm.stroke_path(&p, &paint(*color), &s, t, None);
                    }
                }
                Item::Line {
                    x0,
                    y0,
                    x1,
                    y1,
                    width,
                    color,
                } => {
                    // Crisp hairlines: snap to pixel centres in device space.
                    let snap = |v: f32| (v * scale).floor() + 0.5;
                    let mut pb = PathBuilder::new();
                    pb.move_to(snap(*x0), snap(*y0));
                    pb.line_to(snap(*x1), snap(*y1));
                    if let Some(p) = pb.finish() {
                        let s = Stroke {
                            width: (width * scale).max(1.0).round(),
                            line_cap: LineCap::Butt,
                            ..Stroke::default()
                        };
                        pm.stroke_path(&p, &paint(*color), &s, Transform::identity(), None);
                    }
                }
                Item::Dot { cx, cy, r, color } => {
                    if let Some(p) = PathBuilder::from_circle(*cx, *cy, *r) {
                        pm.fill_path(&p, &paint(*color), FillRule::Winding, t, None);
                    }
                }
                Item::Text {
                    x,
                    baseline,
                    size,
                    weight,
                    color,
                    text: s,
                    align,
                    max_width,
                } => {
                    let content = match max_width {
                        Some(mw) => text.fit(s, size * scale, *weight, mw * scale),
                        None => s.clone(),
                    };
                    text.draw(
                        pm,
                        x * scale,
                        baseline * scale,
                        size * scale,
                        *weight,
                        *color,
                        &content,
                        *align,
                    );
                }
                Item::Icon { kind, rect, color } => {
                    let r = Rect::new(rect.x * scale, rect.y * scale, rect.w * scale, rect.h * scale);
                    icons::draw(pm, *kind, r, *color);
                }
            }
        }
        self.frames += 1;
        pm
    }
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::{Settings, WindowMode};
    use crate::core::state::Snapshot;
    use crate::ui::scene::ApproxMeasure;
    use crate::ui::theme::{DARK, LIGHT};
    use crate::ui::view::ViewModel;
    use crate::ui::widget::{WidgetState, build};

    #[test]
    fn renders_rounded_translucent_window_at_any_scale() {
        let mut text = TextEngine::load(&crate::platform::system::font_specs());
        let vm = ViewModel::build(
            &Snapshot::empty(crate::core::scheduler::initial_statuses(&Settings::default())),
            &Settings::default(),
            std::time::SystemTime::now(),
            0,
        );
        let mut r = Renderer::new();
        for scale in [1.0f32, 1.25, 2.0] {
            for (mode, pal) in [(WindowMode::Expanded, &DARK), (WindowMode::Compact, &LIGHT)] {
                let s = build(&vm, &WidgetState::new(mode), pal, &ApproxMeasure);
                let pm = r.render(&s, scale, &mut text);
                assert_eq!((pm.width(), pm.height()), pixel_size(&s, scale));
                // Rounded corner: the very corner pixel is fully transparent.
                assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0);
                // Body: the panel is nearly opaque.
                let c = pm.pixel(pm.width() / 2, pm.height() / 2).unwrap();
                assert!(c.alpha() > 200, "body alpha {}", c.alpha());
            }
        }
        assert_eq!(r.frames, 6);
    }
}
