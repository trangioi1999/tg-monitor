//! macOS system integration: paths, phys footprint, login item, `open`, time zone, fonts.

use std::path::{Path, PathBuf};

use crate::ui::text::FontSpec;

const AGENT_LABEL: &str = "com.rustaimonitor.widget";

/// `~/Library/Application Support/RustAIMonitor`
pub fn data_dir() -> PathBuf {
    super::super::home_dir()
        .map(|h| h.join("Library/Application Support"))
        .unwrap_or_else(std::env::temp_dir)
        .join("RustAIMonitor")
}

/// Physical footprint, the "Memory" figure Activity Monitor shows. RSS also
/// counts shared framework pages and overstates what the app itself uses.
pub fn self_memory_bytes() -> Option<u64> {
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid rusage_info_v2 buffer for the V2 flavor.
    let r = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            (&mut info as *mut libc::rusage_info_v2).cast::<libc::rusage_info_t>(),
        )
    };
    (r == 0).then_some(info.ri_phys_footprint)
}

fn agent_plist() -> Option<PathBuf> {
    super::super::home_dir().map(|h| h.join("Library/LaunchAgents").join(format!("{AGENT_LABEL}.plist")))
}

pub fn is_launch_at_login() -> bool {
    agent_plist().is_some_and(|p| p.exists())
}

/// A per-user LaunchAgent. Unlike `SMAppService`, it works for unsigned builds. macOS 13+
/// shows a "Background item added" notice, which the user can manage in Login Items.
pub fn set_launch_at_login(enabled: bool) -> std::io::Result<()> {
    let path = agent_plist().ok_or_else(|| std::io::Error::other("no home directory"))?;
    if !enabled {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    let exe = exe
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>{AGENT_LABEL}</string>
    <key>ProgramArguments</key><array><string>{exe}</string></array>
    <key>RunAtLoad</key><true/>
    <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
"#
    );
    crate::storage::settings::write_atomic(&path, plist.as_bytes())
}

pub fn open_path(path: &Path) {
    let _ = std::process::Command::new("/usr/bin/open").arg(path).spawn();
}

/// Seconds to add to UTC to get local time.
pub fn utc_offset_secs() -> i32 {
    // SAFETY: localtime_r writes into the provided `tm`.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff as i32
        }
    }
}

pub fn font_specs() -> (Vec<FontSpec>, Vec<FontSpec>) {
    // SF Pro is a variable font: one mapping serves both weights.
    let sf = "/System/Library/Fonts/SFNS.ttf";
    let helvetica = "/System/Library/Fonts/HelveticaNeue.ttc";
    let arial = "/System/Library/Fonts/Supplemental/Arial.ttf";
    let arial_bold = "/System/Library/Fonts/Supplemental/Arial Bold.ttf";
    (
        vec![
            FontSpec::new(sf, 0, Some(400.0)),
            FontSpec::new(helvetica, 0, None),
            FontSpec::new(arial, 0, None),
        ],
        vec![
            FontSpec::new(sf, 0, Some(600.0)),
            FontSpec::new(helvetica, 1, None),
            FontSpec::new(arial_bold, 0, None),
        ],
    )
}
