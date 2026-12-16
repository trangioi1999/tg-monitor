//! Glyph coverage from DirectWrite, so text looks like the rest of Windows.
//!
//! Layout (glyph ids, advances, kerning) still comes from `ab_glyph`, reading the
//! same font files, so measurements are identical on every OS. Only the pixels of
//! each glyph come from DirectWrite: grayscale anti-aliasing with its symmetric
//! rendering mode and vertical grid fitting, the look of modern Windows apps.

use std::mem::ManuallyDrop;

use ::windows::Win32::Foundation::RECT;
use ::windows::Win32::Graphics::DirectWrite::*;
use ::windows::core::{BOOL, HSTRING};

/// A rasterized glyph: offset of its top-left from the pen position on the
/// baseline, its size, and one coverage byte per pixel.
pub struct GlyphMask {
    pub left: i32,
    pub top: i32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub struct GlyphRasterizer {
    factory: IDWriteFactory2,
    faces: Vec<Option<IDWriteFontFace>>,
}

fn open_face(factory: &IDWriteFactory2, path: &str, index: u32) -> Option<IDWriteFontFace> {
    // SAFETY: plain COM calls with valid arguments; the out-parameters live on the stack.
    unsafe {
        let file = factory.CreateFontFileReference(&HSTRING::from(path), None).ok()?;
        let mut supported = BOOL::default();
        let mut file_type = DWRITE_FONT_FILE_TYPE::default();
        let mut face_type = DWRITE_FONT_FACE_TYPE::default();
        let mut faces = 0u32;
        file.Analyze(&mut supported, &mut file_type, Some(&mut face_type), &mut faces)
            .ok()?;
        if !supported.as_bool() || index >= faces {
            return None;
        }
        factory
            .CreateFontFace(face_type, &[Some(file)], index, DWRITE_FONT_SIMULATIONS_NONE)
            .ok()
    }
}

impl GlyphRasterizer {
    /// One face per font slot of the text engine: (file path, face index).
    /// Returns None if DirectWrite is unavailable; text then falls back to ab_glyph.
    pub fn new(fonts: &[Option<(String, u32)>]) -> Option<GlyphRasterizer> {
        // SAFETY: creating the shared DirectWrite factory has no preconditions.
        let factory: IDWriteFactory2 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.ok()?;
        let faces: Vec<_> = fonts
            .iter()
            .map(|f| f.as_ref().and_then(|(path, index)| open_face(&factory, path, *index)))
            .collect();
        if faces.iter().all(Option::is_none) {
            return None;
        }
        Some(GlyphRasterizer { factory, faces })
    }

    /// Coverage of one glyph at `size_px` (pixels per em), with the pen at
    /// `sub_x` (0..1) pixels right of a whole pixel. None if this font slot has
    /// no DirectWrite face or DirectWrite fails; the caller uses ab_glyph then.
    pub fn rasterize(&self, font: usize, glyph: u16, size_px: f32, sub_x: f32) -> Option<GlyphMask> {
        let face = self.faces.get(font)?.as_ref()?;
        let indices = [glyph];
        let advances = [0.0f32];
        let offsets = [DWRITE_GLYPH_OFFSET::default()];
        let run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(face.clone())),
            fontEmSize: size_px,
            glyphCount: 1,
            glyphIndices: indices.as_ptr(),
            glyphAdvances: advances.as_ptr(),
            glyphOffsets: offsets.as_ptr(),
            isSideways: BOOL(0),
            bidiLevel: 0,
        };
        // SAFETY: `run` points at the arrays above, which outlive the call. The
        // texture buffer is exactly width × height bytes, as ALIASED_1x1 needs.
        let result = unsafe {
            (|| {
                let analysis = self
                    .factory
                    .CreateGlyphRunAnalysis(
                        &run,
                        None,
                        DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                        DWRITE_MEASURING_MODE_NATURAL,
                        DWRITE_GRID_FIT_MODE_DEFAULT,
                        DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                        sub_x,
                        0.0,
                    )
                    .ok()?;
                let b: RECT = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1).ok()?;
                let (w, h) = ((b.right - b.left).max(0) as u32, (b.bottom - b.top).max(0) as u32);
                let mut data = vec![0u8; (w * h) as usize];
                if w > 0 && h > 0 {
                    analysis
                        .CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &b, &mut data)
                        .ok()?;
                }
                Some(GlyphMask {
                    left: b.left,
                    top: b.top,
                    w,
                    h,
                    data,
                })
            })()
        };
        // The run held its own reference to the face.
        let mut font_face = run.fontFace;
        // SAFETY: dropped exactly once, here.
        unsafe { ManuallyDrop::drop(&mut font_face) };
        result
    }
}
