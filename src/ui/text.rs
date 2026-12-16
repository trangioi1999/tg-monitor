//! Text rendering with system fonts.
//!
//! Font files are memory-mapped, so their pages are file-backed and can be
//! reclaimed. They are not heap memory. `ab_glyph` parses them lazily. Glyph
//! coverage is cached per (font, glyph, size, sub-pixel offset), and the cache
//! is bounded.

use std::collections::HashMap;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, VariableFont, point};
use tiny_skia::Pixmap;

use super::scene::{Align, Weight};
use super::theme::Rgba;

/// A font file candidate: path, face index (for .ttc collections), and optional `wght` axis value.
#[derive(Debug, Clone)]
pub struct FontSpec {
    pub path: String,
    pub index: u32,
    pub weight: Option<f32>,
}

impl FontSpec {
    pub fn new(path: impl Into<String>, index: u32, weight: Option<f32>) -> FontSpec {
        FontSpec {
            path: path.into(),
            index,
            weight,
        }
    }
}

/// Font candidates per face. The first loadable candidate of each list is used.
#[derive(Debug, Clone, Default)]
pub struct FontSet {
    pub regular: Vec<FontSpec>,
    pub semibold: Vec<FontSpec>,
    pub bold: Vec<FontSpec>,
    pub mono: Vec<FontSpec>,
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct GlyphKey {
    font: u8,
    glyph: u16,
    size_q: u32,
    sub_x: u8,
}

struct Coverage {
    left: i32,
    top: i32,
    w: u32,
    h: u32,
    data: Vec<u8>,
}

const MAX_CACHED_GLYPHS: usize = 768;
const SUBPIXEL_STEPS: f32 = 4.0;

pub struct TextEngine {
    fonts: [Option<FontRef<'static>>; 4],
    /// Windows: glyph pixels from DirectWrite (layout stays with ab_glyph).
    #[cfg(windows)]
    dwrite: Option<crate::platform::glyphs::GlyphRasterizer>,
    cache: HashMap<GlyphKey, Coverage>,
    /// Slight coverage boost: grayscale AA on a dark background otherwise looks thin.
    gamma: [u8; 256],
}

fn map_file(path: &str, mapped: &mut Vec<(String, &'static [u8])>) -> Option<&'static [u8]> {
    if let Some((_, b)) = mapped.iter().find(|(p, _)| p == path) {
        return Some(b);
    }
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: system font files are not modified while we run. A truncated file
    // would make ab_glyph fail to parse it. It would not cause memory unsafety
    // in our own code beyond what the mapping itself allows.
    let mmap = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    // Fonts live for the whole process, so the mapping is leaked on purpose.
    let bytes: &'static [u8] = &Box::leak(Box::new(mmap))[..];
    mapped.push((path.to_owned(), bytes));
    Some(bytes)
}

type Loaded = (FontRef<'static>, FontSpec);

fn open(spec: &FontSpec, mapped: &mut Vec<(String, &'static [u8])>) -> Option<Loaded> {
    let bytes = map_file(&spec.path, mapped)?;
    let mut font = FontRef::try_from_slice_and_index(bytes, spec.index).ok()?;
    if let Some(w) = spec.weight {
        font.set_variation(b"wght", w);
    }
    Some((font, spec.clone()))
}

impl TextEngine {
    /// Uses the first loadable candidate for each face. Semibold falls back to regular,
    /// bold to semibold, and mono to regular.
    pub fn load(set: &FontSet) -> TextEngine {
        let mut mapped = Vec::new();
        let reg = set.regular.iter().find_map(|s| open(s, &mut mapped));
        let semi = set
            .semibold
            .iter()
            .find_map(|s| open(s, &mut mapped))
            .or_else(|| reg.clone());
        let bold = set
            .bold
            .iter()
            .find_map(|s| open(s, &mut mapped))
            .or_else(|| semi.clone());
        let mono = set
            .mono
            .iter()
            .find_map(|s| open(s, &mut mapped))
            .or_else(|| reg.clone());
        if reg.is_none() {
            tracing::warn!("no usable system font found; text will not be drawn");
        }
        let slots = [reg, semi, bold, mono];
        // DirectWrite renders a static face from its file; a variable font at a
        // chosen weight stays with ab_glyph so both agree on the glyph shapes.
        #[cfg(windows)]
        let dwrite = {
            let files: Vec<Option<(String, u32)>> = slots
                .iter()
                .map(|s| {
                    s.as_ref()
                        .filter(|(_, spec)| spec.weight.is_none())
                        .map(|(_, spec)| (spec.path.clone(), spec.index))
                })
                .collect();
            crate::platform::glyphs::GlyphRasterizer::new(&files)
        };
        let [reg, semi, bold, mono] = slots.map(|s| s.map(|(f, _)| f));
        let mut gamma = [0u8; 256];
        for (i, g) in gamma.iter_mut().enumerate() {
            *g = ((i as f32 / 255.0).powf(0.82) * 255.0).round() as u8;
        }
        TextEngine {
            fonts: [reg, semi, bold, mono],
            #[cfg(windows)]
            dwrite,
            cache: HashMap::new(),
            gamma,
        }
    }

    pub fn has_font(&self) -> bool {
        self.fonts[0].is_some()
    }

    fn font(&self, weight: Weight) -> Option<(u8, &FontRef<'static>)> {
        let idx = match weight {
            Weight::Regular => 0,
            Weight::Semibold => 1,
            Weight::Bold => 2,
            Weight::Mono => 3,
        };
        self.fonts[idx].as_ref().map(|f| (idx as u8, f))
    }

    /// `size_px` is the em size in pixels, as in CSS. `PxScale` is relative to the
    /// font's height (ascent − descent), so convert. (`pt_to_px_scale` would also
    /// multiply by 96/72 and draw everything a third too large.)
    fn scale_for(font: &FontRef<'static>, size_px: f32) -> PxScale {
        match font.units_per_em() {
            Some(upem) if upem > 0.0 => PxScale::from(size_px * font.height_unscaled() / upem),
            _ => PxScale::from(size_px),
        }
    }

    /// Glyphs with their pen x offsets, kerned.
    fn shape(&self, text: &str, size_px: f32, weight: Weight) -> (Vec<(GlyphId, f32)>, f32) {
        let Some((_, font)) = self.font(weight) else {
            return (Vec::new(), 0.0);
        };
        let sf = font.as_scaled(Self::scale_for(font, size_px));
        let mut out = Vec::with_capacity(text.len());
        let mut x = 0.0;
        let mut prev: Option<GlyphId> = None;
        for ch in text.chars() {
            let gid = sf.glyph_id(ch);
            if let Some(p) = prev {
                x += sf.kern(p, gid);
            }
            out.push((gid, x));
            x += sf.h_advance(gid);
            prev = Some(gid);
        }
        (out, x)
    }

    pub fn measure(&self, text: &str, size_px: f32, weight: Weight) -> f32 {
        self.shape(text, size_px, weight).1
    }

    /// Shortens `text` with an ellipsis so that it fits `max_width`.
    pub fn fit(&self, text: &str, size_px: f32, weight: Weight, max_width: f32) -> String {
        if self.measure(text, size_px, weight) <= max_width {
            return text.to_owned();
        }
        let mut chars: Vec<char> = text.chars().collect();
        while !chars.is_empty() {
            chars.pop();
            let candidate: String = chars.iter().collect::<String>().trim_end().to_owned() + "…";
            if self.measure(&candidate, size_px, weight) <= max_width {
                return candidate;
            }
        }
        "…".into()
    }

    /// Draws text in pixel space. `x` is the anchor for `align`, `baseline` the baseline y.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        pm: &mut Pixmap,
        x: f32,
        baseline: f32,
        size_px: f32,
        weight: Weight,
        color: Rgba,
        text: &str,
        align: Align,
    ) {
        let Some((font_idx, font)) = self.font(weight) else {
            return;
        };
        let font = font.clone();
        let scale = Self::scale_for(&font, size_px);
        let (glyphs, width) = self.shape(text, size_px, weight);
        let start = match align {
            Align::Left => x,
            Align::Right => x - width,
            Align::Center => x - width / 2.0,
        };
        let by = baseline.round() as i32;
        if self.cache.len() > MAX_CACHED_GLYPHS {
            self.cache.clear();
        }
        for (gid, gx) in glyphs {
            let pen = start + gx;
            let mut ix = pen.floor();
            let mut sub = ((pen - ix) * SUBPIXEL_STEPS).round() as u8;
            if sub as f32 >= SUBPIXEL_STEPS {
                ix += 1.0;
                sub = 0;
            }
            let key = GlyphKey {
                font: font_idx,
                glyph: gid.0,
                size_q: (size_px * 4.0) as u32,
                sub_x: sub,
            };
            let gamma = &self.gamma;
            #[cfg(windows)]
            let dwrite = self.dwrite.as_ref();
            let cov = self.cache.entry(key).or_insert_with(|| {
                #[cfg(windows)]
                if let Some(m) =
                    dwrite.and_then(|d| d.rasterize(font_idx as usize, gid.0, size_px, sub as f32 / SUBPIXEL_STEPS))
                {
                    return Coverage {
                        left: m.left,
                        top: m.top,
                        w: m.w,
                        h: m.h,
                        data: m.data.iter().map(|&c| gamma[c as usize]).collect(),
                    };
                }
                let glyph = gid.with_scale_and_position(scale, point(sub as f32 / SUBPIXEL_STEPS, 0.0));
                match font.outline_glyph(glyph) {
                    Some(og) => {
                        let b = og.px_bounds();
                        let (w, h) = (b.width() as u32, b.height() as u32);
                        let mut data = vec![0u8; (w * h) as usize];
                        og.draw(|gx, gy, c| {
                            if gx < w && gy < h {
                                data[(gy * w + gx) as usize] = gamma[(c.clamp(0.0, 1.0) * 255.0) as usize];
                            }
                        });
                        Coverage {
                            left: b.min.x as i32,
                            top: b.min.y as i32,
                            w,
                            h,
                            data,
                        }
                    }
                    None => Coverage {
                        left: 0,
                        top: 0,
                        w: 0,
                        h: 0,
                        data: Vec::new(),
                    },
                }
            });
            blit(pm, ix as i32 + cov.left, by + cov.top, cov, color);
        }
    }
}

/// Blends a coverage mask in a straight-alpha colour into a premultiplied RGBA pixmap.
fn blit(pm: &mut Pixmap, x0: i32, y0: i32, cov: &Coverage, color: Rgba) {
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    let data = pm.data_mut();
    for gy in 0..cov.h as i32 {
        let y = y0 + gy;
        if y < 0 || y >= ph {
            continue;
        }
        for gx in 0..cov.w as i32 {
            let x = x0 + gx;
            if x < 0 || x >= pw {
                continue;
            }
            let c = cov.data[(gy * cov.w as i32 + gx) as usize] as u32;
            if c == 0 {
                continue;
            }
            let sa = color.3 as u32 * c / 255;
            let i = ((y * pw + x) * 4) as usize;
            let inv = 255 - sa;
            let px = &mut data[i..i + 4];
            px[0] = ((color.0 as u32 * sa + px[0] as u32 * inv) / 255) as u8;
            px[1] = ((color.1 as u32 * sa + px[1] as u32 * inv) / 255) as u8;
            px[2] = ((color.2 as u32 * sa + px[2] as u32 * inv) / 255) as u8;
            px[3] = (sa + px[3] as u32 * inv / 255) as u8;
        }
    }
}

impl super::scene::Measure for TextEngine {
    fn width(&self, text: &str, size: f32, weight: Weight) -> f32 {
        if self.has_font() {
            self.measure(text, size, weight)
        } else {
            super::scene::ApproxMeasure.width(text, size, weight)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Option<TextEngine> {
        let e = TextEngine::load(&crate::platform::system::font_specs());
        e.has_font().then_some(e)
    }

    #[test]
    fn measures_and_fits() {
        let Some(e) = engine() else {
            eprintln!("no system font on this host; skipping");
            return;
        };
        let w = e.measure("TG Monitor", 17.0, Weight::Semibold);
        assert!(w > 50.0 && w < 150.0, "width {w}");
        assert!(e.measure("TG Monitor", 34.0, Weight::Semibold) > w * 1.8);
        let fitted = e.fit(
            "Not connected. Use the tray menu to set up Claude usage",
            12.0,
            Weight::Regular,
            120.0,
        );
        assert!(fitted.ends_with('…'));
        assert!(e.measure(&fitted, 12.0, Weight::Regular) <= 120.0);
        assert_eq!(e.fit("ok", 12.0, Weight::Regular, 120.0), "ok");
    }

    #[test]
    fn draws_pixels() {
        let Some(mut e) = engine() else { return };
        let mut pm = Pixmap::new(120, 30).unwrap();
        e.draw(
            &mut pm,
            4.0,
            20.0,
            16.0,
            Weight::Regular,
            Rgba::rgb(255, 255, 255),
            "Hello",
            Align::Left,
        );
        assert!(pm.pixels().iter().any(|p| p.alpha() > 200));
        // Premultiplied invariant holds.
        assert!(pm.pixels().iter().all(|p| p.red() <= p.alpha()));
    }
}
