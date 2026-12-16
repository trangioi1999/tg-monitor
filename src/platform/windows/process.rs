//! Launching and locating CLIs on Windows.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;

/// Install locations of the supported CLIs, beyond PATH.
pub fn cli_search_dirs() -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut dirs = Vec::new();
    if let Some(home) = env("USERPROFILE") {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".kiro").join("bin"));
    }
    if let Some(app) = env("APPDATA") {
        dirs.push(app.join("npm"));
    }
    if let Some(local) = env("LOCALAPPDATA") {
        dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
        dirs.push(local.join("Programs").join("kiro-cli"));
    }
    dirs
}

/// Never flash a console window for background CLI queries.
pub fn configure_background_command(cmd: &mut std::process::Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}
