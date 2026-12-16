//! Menu bar extra image: a template image, so macOS tints it for light/dark menu bars.

pub fn tray_icon_image() -> (Vec<u8>, u32, bool) {
    (crate::ui::icons::tray_icon_rgba(36, true), 36, true)
}
