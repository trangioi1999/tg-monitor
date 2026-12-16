//! Win32 presenter and window tweaks.
//!
//! The widget is a layered window (`WS_EX_LAYERED`) updated with `UpdateLayeredWindow`
//! from a premultiplied BGRA DIB. That gives true per-pixel alpha (rounded,
//! translucent corners) with no DWM tricks. Stack validation showed it works on
//! real Windows. The DIB is reused while the size stays the same.

use std::ffi::c_void;

use ::windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, SIZE, WPARAM};
use ::windows::Win32::Graphics::Gdi::*;
use ::windows::Win32::UI::Controls::{
    ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TOOLTIPS_CLASSW, TTF_IDISHWND, TTF_SUBCLASS,
    TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use ::windows::Win32::UI::WindowsAndMessaging::*;
use ::windows::core::PWSTR;
use tiny_skia::Pixmap;
use tray_icon::menu::{ContextMenu, Menu};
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

pub struct Presenter {
    dib: Option<Dib>,
    tooltip: Option<HWND>,
    tip_text: Vec<u16>,
}

impl Presenter {
    pub fn new() -> Presenter {
        Presenter {
            dib: None,
            tooltip: None,
            tip_text: Vec::new(),
        }
    }

    pub fn present(&mut self, window: &Window, pm: &Pixmap) {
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
            let screen = GetDC(None);
            let size = SIZE { cx: w, cy: h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if let Err(e) = UpdateLayeredWindow(
                hwnd,
                Some(screen),
                None,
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
        }
    }

    /// A native tooltip for the whole widget (multi-line provider summary).
    pub fn set_tooltip(&mut self, window: &Window, text: &str) {
        let Some(owner) = hwnd(window) else { return };
        self.tip_text = text.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: owner is live. `tip_text` outlives the SendMessage calls, which copy it.
        unsafe {
            let created = self.tooltip.is_none();
            if created {
                let icc = INITCOMMONCONTROLSEX {
                    dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                    dwICC: ICC_WIN95_CLASSES,
                };
                let _ = InitCommonControlsEx(&icc);
                let Ok(tip) = CreateWindowExW(
                    WS_EX_TOPMOST,
                    TOOLTIPS_CLASSW,
                    None,
                    WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX),
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    Some(owner),
                    None,
                    None,
                    None,
                ) else {
                    return;
                };
                SendMessageW(tip, TTM_SETMAXTIPWIDTH, Some(WPARAM(0)), Some(LPARAM(420)));
                self.tooltip = Some(tip);
            }
            let Some(tip) = self.tooltip else { return };
            let info = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_IDISHWND | TTF_SUBCLASS,
                hwnd: owner,
                uId: owner.0 as usize,
                lpszText: PWSTR(self.tip_text.as_mut_ptr()),
                ..Default::default()
            };
            let msg = if created { TTM_ADDTOOLW } else { TTM_UPDATETIPTEXTW };
            SendMessageW(tip, msg, Some(WPARAM(0)), Some(LPARAM(&info as *const _ as isize)));
        }
    }
}

impl Default for Presenter {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        if let Some(tip) = self.tooltip.take() {
            // SAFETY: we created this window.
            unsafe {
                let _ = DestroyWindow(tip);
            }
        }
    }
}

/// Windows-specific window attributes. Transparency comes from the layered
/// presenter, not from winit's DWM blur-behind path.
pub fn platform_attributes(attrs: WindowAttributes) -> WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    attrs.with_skip_taskbar(true).with_transparent(false)
}

pub fn configure(_window: &Window) {}

pub fn show_context_menu(window: &Window, menu: &Menu) {
    if let Some(h) = hwnd(window) {
        // SAFETY: h is a live top-level window of this thread.
        unsafe {
            menu.show_context_menu_for_hwnd(h.0 as isize, None);
        }
    }
}
