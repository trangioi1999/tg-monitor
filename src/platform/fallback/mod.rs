//! Fallback for other hosts (Linux CI/dev). It has no window, so only the shared
//! logic, the tests, and the `statusline` bridge run here.

pub mod system {
    use std::path::PathBuf;

    pub fn data_dir() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| super::super::home_dir().map(|h| h.join(".config")))
            .unwrap_or_else(std::env::temp_dir)
            .join("rust-ai-monitor")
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

    pub fn utc_offset_secs() -> i32 {
        0
    }

    pub fn font_specs() -> (Vec<crate::ui::text::FontSpec>, Vec<crate::ui::text::FontSpec>) {
        use crate::ui::text::FontSpec;
        let reg = [
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        ];
        let semi = [
            "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
        ];
        (
            reg.iter().map(|p| FontSpec::new(*p, 0, None)).collect(),
            semi.iter().map(|p| FontSpec::new(*p, 0, None)).collect(),
        )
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
