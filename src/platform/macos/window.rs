//! AppKit presenter and window tweaks.
//!
//! The widget is a borderless, non-opaque `NSWindow` (winit `transparent`). Its
//! content view is layer-backed, and the layer shows an `NSBitmapImageRep` holding
//! the premultiplied RGBA pixmap. Stack validation showed per-pixel alpha working
//! on Apple silicon and Intel. softbuffer cannot do this: it drops alpha on macOS.

use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage, NSView, NSWindow, NSWindowCollectionBehavior,
};
use objc2_foundation::NSSize;
use objc2_quartz_core::{CALayer, CATransaction};
use tiny_skia::Pixmap;
use tray_icon::menu::{ContextMenu, Menu};
use winit::dpi::PhysicalPosition;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowAttributes};

pub use super::tray::tray_icon_image;

fn ns_view(window: &Window) -> Option<Retained<NSView>> {
    match window.window_handle().ok()?.as_raw() {
        // SAFETY: winit guarantees a valid NSView for the window's lifetime, and these
        // functions run on the main thread (inside event loop callbacks).
        RawWindowHandle::AppKit(h) => unsafe { Retained::retain(h.ns_view.as_ptr().cast::<NSView>()) },
        _ => None,
    }
}

fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
    ns_view(window)?.window()
}

/// The shell resizes the window before presenting.
pub const RESIZE_BY_PRESENT: bool = false;

pub struct Presenter;

impl Presenter {
    pub fn new() -> Presenter {
        Presenter
    }

    /// Shows the pixmap, and moves the window's top-left to `pos` (physical) in the
    /// same run loop turn when given. The shell sizes the window to the pixmap.
    pub fn present(&mut self, window: &Window, pm: &Pixmap, pos: Option<PhysicalPosition<i32>>) {
        let Some(view) = ns_view(window) else { return };
        let scale = window.scale_factor();
        let (w, h) = (pm.width() as isize, pm.height() as isize);
        // SAFETY: the bitmap rep allocates its own buffer of bytesPerRow*height bytes,
        // which we fill completely. All AppKit calls happen on the main thread.
        unsafe {
            let Some(rep) = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                w,
                h,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                NSBitmapFormat(0), // alpha last, premultiplied: tiny-skia's layout
                w * 4,
                32,
            ) else {
                return;
            };
            let dst = std::slice::from_raw_parts_mut(rep.bitmapData(), (w * h * 4) as usize);
            dst.copy_from_slice(pm.data());
            let points = NSSize::new(w as f64 / scale, h as f64 / scale);
            rep.setSize(points);
            let image = NSImage::initWithSize(NSImage::alloc(), points);
            image.addRepresentation(&rep);
            view.setWantsLayer(true);
            if let Some(root) = view.layer() {
                // The image goes on a sublayer of our own, not on the view's layer:
                // AppKit redraws a view's own layer when the window is shown or
                // becomes key, which wiped the contents of the menu and Settings
                // (painted once as they open) and left them fully transparent.
                let content = match root.sublayers().and_then(|subs| subs.firstObject()) {
                    Some(l) => l,
                    None => {
                        let l = CALayer::new();
                        root.addSublayer(&l);
                        l
                    }
                };
                // No implicit animations: a new frame replaces the old one at once.
                CATransaction::begin();
                CATransaction::setDisableActions(true);
                content.setFrame(root.bounds());
                let obj: &AnyObject = &image;
                content.setContents(Some(obj));
                content.setContentsScale(scale);
                CATransaction::commit();
            }
        }
        if let Some(p) = pos {
            window.set_outer_position(p);
        }
        // The window shadow follows the alpha shape. Recompute it for the new content.
        if let Some(win) = view.window() {
            win.invalidateShadow();
        }
    }
}

impl Default for Presenter {
    fn default() -> Self {
        Self::new()
    }
}

pub fn platform_attributes(attrs: WindowAttributes) -> WindowAttributes {
    use winit::platform::macos::WindowAttributesExtMacOS;
    attrs
        .with_transparent(true)
        .with_has_shadow(true)
        .with_movable_by_window_background(false)
}

/// Floating widget behaviour: it shows on every Space and over full-screen apps,
/// stays out of Cmd+` cycling, and does not hide when another app is active.
/// Window levels keep the widget on top on macOS; nothing to re-assert.
pub fn keep_on_top(_window: &Window) {}

pub fn configure(window: &Window) {
    if let Some(win) = ns_window(window) {
        win.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        win.setHidesOnDeactivate(false);
    }
}

pub fn show_context_menu(window: &Window, menu: &Menu) {
    if let Some(view) = ns_view(window) {
        // SAFETY: the view is alive and we are on the main thread.
        unsafe {
            menu.show_context_menu_for_nsview(Retained::as_ptr(&view).cast(), None);
        }
    }
}
