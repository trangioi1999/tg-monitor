//! Notification-area icon image.

/// RGBA pixels, size, and whether it is a template image (macOS only).
pub fn tray_icon_image() -> (Vec<u8>, u32, bool) {
    (crate::ui::icons::tray_icon_rgba(32, false), 32, false)
}
