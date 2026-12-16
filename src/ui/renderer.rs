//! Rasterizes a `Scene` into a premultiplied RGBA pixmap at a given scale factor.
//! The pixmap is reused between frames when the size does not change.

use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

use super::icons;
use super::scene::{Item, Rect, Scene};
use super::text::TextEngine;

pub struct Renderer {
    pixmap: Option<Pixmap>,
    pub frames: u64,
}

pub fn rounded_rect(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    let rad = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * rad;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(x + w, y + h - rad + k, x + w - rad + k, y + h, x + w - rad, y + h);
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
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
    use crate::ui::scene;
    use crate::ui::view::ViewModel;

    #[test]
    fn renders_rounded_translucent_window_at_any_scale() {
        let (reg, semi) = crate::platform::system::font_specs();
        let mut text = TextEngine::load(&reg, &semi);
        let vm = ViewModel::build(
            &Snapshot::empty(crate::core::scheduler::initial_statuses(&Settings::default())),
            &Settings::default(),
            std::time::SystemTime::now(),
            0,
        );
        let mut r = Renderer::new();
        for scale in [1.0f32, 1.25, 2.0] {
            for mode in [WindowMode::Expanded, WindowMode::Compact] {
                let s = scene::build(mode, &vm, None, &text);
                let pm = r.render(&s, scale, &mut text);
                assert_eq!((pm.width(), pm.height()), pixel_size(&s, scale));
                // Rounded corner: the very corner pixel is fully transparent.
                assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0);
                // Body: translucent background, not opaque.
                let c = pm.pixel(pm.width() / 2, (pm.height() as f32 * 0.5) as u32 + 2).unwrap();
                assert!(c.alpha() > 200, "body alpha {}", c.alpha());
            }
        }
        assert_eq!(r.frames, 6);
    }
}
