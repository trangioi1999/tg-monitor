//! Win32 presenter and window tweaks.
//!
//! The widget is a layered window (`WS_EX_LAYERED`) updated with `UpdateLayeredWindow`
//! from a premultiplied BGRA DIB. That gives true per-pixel alpha (rounded,
//! translucent corners) with no DWM tricks. Stack validation showed it works on
//! real Windows. The DIB is reused while the size stays the same.

use std::ffi::c_void;

use ::windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use ::windows::Win32::Graphics::Gdi::*;
use ::windows::Win32::UI::WindowsAndMessaging::*;
use tiny_skia::Pixmap;
use tray_icon::menu::{ContextMenu, Menu};
use winit::dpi::PhysicalPosition;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowAttributes};

pub use super::tray::tray_icon_image;

fn hwnd(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Dib {
    fn new(w: i32, h: i32) -> Option<Dib> {
        // SAFETY: plain GDI object creation. Every handle is released in Drop.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(dc, bmp.into());
            Some(Dib {
                dc,
                bmp,
                old,
                bits: bits.cast(),
                w,
                h,
            })
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        // SAFETY: handles were created in `new` and are released exactly once.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// `present` sets the window size itself, synchronously, before each update.
pub const RESIZE_BY_PRESENT: bool = true;

pub struct Presenter {
    dib: Option<Dib>,
}

impl Presenter {
    pub fn new() -> Presenter {
        Presenter { dib: None }
    }

    /// Shows the pixmap. The window takes the pixmap's size, and moves to `pos`
    /// (top-left, physical) in the same update when given, so nothing flickers.
    pub fn present(&mut self, window: &Window, pm: &Pixmap, pos: Option<PhysicalPosition<i32>>) {
        let Some(hwnd) = hwnd(window) else { return };
        let (w, h) = (pm.width() as i32, pm.height() as i32);
        // SAFETY: hwnd is a live window owned by winit. The DIB buffer is w*h*4 bytes.
        unsafe {
            // winit recomputes extended styles on some calls (e.g. click-through),
            // so re-assert layered + tool-window (no Alt+Tab entry) on every present.
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let want = ex | WS_EX_LAYERED.0 as isize | WS_EX_TOOLWINDOW.0 as isize;
            if want != ex {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
            }
            if self.dib.as_ref().is_none_or(|d| d.w != w || d.h != h) {
                self.dib = None;
                self.dib = Dib::new(w, h);
            }
            let Some(dib) = &self.dib else { return };
            let dst = std::slice::from_raw_parts_mut(dib.bits, (w * h * 4) as usize);
            for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(pm.data().as_chunks::<4>().0) {
                // tiny-skia: premultiplied RGBA → GDI: premultiplied BGRA
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
            // Size (and move) the window synchronously first. UpdateLayeredWindow
            // alone does not reliably resize: winit applies its own sizes with
            // SWP_ASYNCWINDOWPOS (at creation, on DPI changes), and a stale one
            // landing later left the window smaller than the bitmap, which clipped
            // the panel. The shell also re-presents on any Resized that does not
            // match (see `Shell::window_event`).
            let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
            let (x, y) = match pos {
                Some(p) => (p.x, p.y),
                None => {
                    flags |= SWP_NOMOVE;
                    (0, 0)
                }
            };
            if let Err(e) = SetWindowPos(hwnd, None, x, y, w, h, flags) {
                tracing::warn!("SetWindowPos {w}x{h} failed: {e}");
            }
            let screen = GetDC(None);
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let dst_pos = pos.map(|p| POINT { x: p.x, y: p.y });
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if let Err(e) = UpdateLayeredWindow(
                hwnd,
                Some(screen),
                dst_pos.as_ref().map(|p| p as *const POINT),
                Some(&size),
                Some(dib.dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            ) {
                tracing::warn!("UpdateLayeredWindow failed: {e}");
            }
            ReleaseDC(None, screen);
            let mut r = ::windows::Win32::Foundation::RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok() && (r.right - r.left != w || r.bottom - r.top != h) {
                tracing::warn!(
                    "window is {}x{} after presenting {w}x{h}",
                    r.right - r.left,
                    r.bottom - r.top
                );
            }
        }
    }
}

impl Default for Presenter {
    fn default() -> Self {
        Self::new()
    }
}

/// Windows-specific window attributes. Transparency comes from the layered
/// presenter, not from winit's DWM blur-behind path.
pub fn platform_attributes(attrs: WindowAttributes) -> WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    attrs.with_skip_taskbar(true).with_transparent(false)
}

pub fn configure(_window: &Window) {}

/// Puts a visible always-on-top widget back on top, and back on screen.
///
/// The taskbar is a topmost window too: clicking it raises it over other
/// topmost windows, so a widget placed on the taskbar vanished behind it.
/// "Show desktop" (Win+D) can also hide it. Called every few seconds; it does
/// not take focus and costs one SetWindowPos.
pub fn keep_on_top(window: &Window) {
    let Some(h) = hwnd(window) else { return };
    // SAFETY: h is a live window owned by winit.
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        let _ = SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

pub fn show_context_menu(window: &Window, menu: &Menu) {
    if let Some(h) = hwnd(window) {
        // SAFETY: h is a live top-level window of this thread.
        unsafe {
            menu.show_context_menu_for_hwnd(h.0 as isize, None);
        }
    }
}

/// Copies a rectangle of the screen, as composed (layered windows included),
/// into a 32-bit BMP file. Used only by the `--bench` UI walk, to see what the
/// windows really look like on a real desktop.
pub fn capture_screen(x: i32, y: i32, w: i32, h: i32, path: &std::path::Path) -> std::io::Result<()> {
    let err = || std::io::Error::other("screen capture failed");
    if w <= 0 || h <= 0 {
        return Err(err());
    }
    let dib = Dib::new(w, h).ok_or_else(err)?;
    // SAFETY: the screen DC is released below; the DIB holds w*h*4 bytes.
    let pixels = unsafe {
        let screen = GetDC(None);
        let ok = BitBlt(dib.dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, screen);
        ok.map_err(|_| err())?;
        std::slice::from_raw_parts(dib.bits, (w * h * 4) as usize).to_vec()
    };
    let mut out = Vec::with_capacity(54 + pixels.len());
    let file_size = 54 + pixels.len() as u32;
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&(-h).to_le_bytes()); // top-down
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 24]);
    out.extend_from_slice(&pixels);
    std::fs::write(path, out)
}
