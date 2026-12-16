//! Locating CLIs on macOS. Apps started from Finder or at login get a minimal PATH
//! (`/usr/bin:/bin:/usr/sbin:/sbin`), so the usual install locations are searched too.

use std::path::PathBuf;

pub fn cli_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = super::super::home_dir() {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".claude/local"));
        dirs.push(home.join(".kiro/bin"));
        dirs.push(home.join(".npm-global/bin"));
        dirs.push(home.join(".bun/bin"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
}

pub fn configure_background_command(_cmd: &mut std::process::Command) {}

/// `<name>.app` in /Applications or ~/Applications.
pub fn app_installed(name: &str) -> bool {
    let app = format!("{name}.app");
    PathBuf::from("/Applications").join(&app).is_dir()
        || super::super::home_dir().is_some_and(|h| h.join("Applications").join(&app).is_dir())
}
