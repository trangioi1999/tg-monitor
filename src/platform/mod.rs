//! OS adapters, selected at compile time.
//!
//! * `system`: data directory, own memory footprint, launch at login.
//! * `process`: where CLIs are installed, and how to launch them without a console.
//! * `window` (Windows/macOS): the native presenter and window tweaks winit lacks.
//! * `install`: copying a downloaded app to its usual place.
//! * `shell` (Windows/macOS): the winit event loop, tray/menu bar, and hotkey, shared by both.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::{glyphs, process, system, window};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use self::macos::{process, system, window};

#[cfg(not(any(windows, target_os = "macos")))]
mod fallback;
#[cfg(not(any(windows, target_os = "macos")))]
pub use self::fallback::{process, system};

pub mod install;
#[cfg(any(windows, target_os = "macos"))]
pub mod shell;
#[cfg(any(windows, target_os = "macos"))]
pub mod tray;

/// `$HOME` (or `%USERPROFILE%`), if set.
pub fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
}
