//! Fallback for other hosts (Linux CI/dev). It has no window, so only the shared
//! logic, the tests, and the `statusline` bridge run here.

pub mod system {
    use std::path::PathBuf;

    pub fn data_dir() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| super::super::home_dir().map(|h| h.join(".config")))
            .unwrap_or_else(std::env::temp_dir)
            .join("tg-monitor")
    }

    /// Data folder name of the older AI Monitor build, next to `data_dir()`.
    pub const LEGACY_DIR_NAME: &str = "rust-ai-monitor";

    pub fn migrate_legacy_autostart() {}

    /// Whole-machine CPU jiffies as (busy, total), from `/proc/stat` where it exists.
    pub fn cpu_times() -> Option<(u64, u64)> {
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        let line = stat.lines().next()?.strip_prefix("cpu ")?;
        let v: Vec<u64> = line.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let total: u64 = v.iter().sum();
        // idle + iowait
        let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
        Some((total.saturating_sub(idle), total))
    }

    pub fn self_memory_bytes() -> Option<u64> {
        None
    }

    pub fn set_launch_at_login(_enabled: bool) -> std::io::Result<()> {
        Err(std::io::Error::other("launch at login is not supported on this OS"))
    }

    pub fn is_launch_at_login() -> bool {
        false
    }

    pub fn open_path(_path: &std::path::Path) {}

    pub fn confirm(_title: &str, _message: &str, _ok_label: &str) -> bool {
        false
    }

    pub fn alert(_title: &str, _message: &str) {}

    pub fn run_in_terminal(
        _program: &std::path::Path,
        _args: &[&str],
        _data_dir: &std::path::Path,
    ) -> std::io::Result<()> {
        Err(std::io::Error::other("not supported on this OS"))
    }

    /// Only Windows keeps user environment variables outside the process environment.
    pub fn user_env(_name: &str) -> Option<String> {
        None
    }

    pub fn utc_offset_secs() -> i32 {
        0
    }

    pub fn font_specs() -> crate::ui::text::FontSet {
        use crate::ui::text::{FontSet, FontSpec};
        let list = |paths: &[&str]| paths.iter().map(|p| FontSpec::new(*p, 0, None)).collect();
        FontSet {
            regular: list(&[
                "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            ]),
            semibold: list(&[
                "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
            ]),
            bold: list(&[
                "/usr/share/fonts/opentype/inter/Inter-Bold.otf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            ]),
            mono: list(&[
                "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            ]),
        }
    }
}

pub mod process {
    use std::path::PathBuf;

    pub fn app_installed(_name: &str) -> bool {
        false
    }

    pub fn cli_search_dirs() -> Vec<PathBuf> {
        let mut dirs = vec![PathBuf::from("/usr/local/bin"), PathBuf::from("/usr/bin")];
        if let Some(h) = super::super::home_dir() {
            dirs.insert(0, h.join(".local/bin"));
        }
        dirs
    }

    pub fn configure_background_command(_cmd: &mut std::process::Command) {}
}
