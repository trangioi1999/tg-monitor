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

/// TCP ports a process listens on, from `lsof` (part of macOS).
pub fn listening_ports(pid: u32) -> Vec<u16> {
    let Ok(out) = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-a", "-p", &pid.to_string(), "-Fn"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    let mut ports: Vec<u16> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix('n')?.rsplit_once(':')?.1.parse().ok())
        .filter(|p| *p != 0)
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}
