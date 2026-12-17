//! Windows system integration: paths, autostart (HKCU Run key), shell open, time zone, fonts.

use std::path::{Path, PathBuf};

use ::windows::Win32::Foundation::ERROR_SUCCESS;
use ::windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use ::windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use ::windows::Win32::UI::Shell::ShellExecuteW;
use ::windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use ::windows::core::{HSTRING, w};

use crate::ui::text::{FontSet, FontSpec};

const RUN_KEY: ::windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE: ::windows::core::PCWSTR = w!("TGMonitor");
/// The Run value of the older AI Monitor build.
const LEGACY_RUN_VALUE: ::windows::core::PCWSTR = w!("RustAIMonitor");
/// Data folder name of the older AI Monitor build, next to `data_dir()`.
pub const LEGACY_DIR_NAME: &str = "RustAIMonitor";

/// `%APPDATA%\TGMonitor`
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("TGMonitor")
}

/// Whole-machine CPU time as (busy, total) in 100 ns units, from `GetSystemTimes`.
pub fn cpu_times() -> Option<(u64, u64)> {
    use ::windows::Win32::Foundation::FILETIME;
    use ::windows::Win32::System::Threading::GetSystemTimes;
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: three valid out pointers.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    // Kernel time includes idle time.
    let total = v(kernel) + v(user);
    Some((total.saturating_sub(v(idle)), total))
}

/// The working set reported by `sysinfo` is what Task Manager shows, so no override is needed.
pub fn self_memory_bytes() -> Option<u64> {
    None
}

fn run_value_exists(name: ::windows::core::PCWSTR) -> bool {
    let mut size = 0u32;
    // SAFETY: valid constant strings; a size query with no output buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    r == ERROR_SUCCESS
}

/// Moves "start with Windows" from the older AI Monitor build to this one.
pub fn migrate_legacy_autostart() {
    if run_value_exists(LEGACY_RUN_VALUE) {
        // SAFETY: valid constant strings.
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, LEGACY_RUN_VALUE);
        }
        if let Err(e) = set_launch_at_login(true) {
            tracing::warn!("cannot move start with Windows to TG Monitor: {e}");
        }
    }
}

pub fn is_launch_at_login() -> bool {
    run_value_exists(RUN_VALUE)
}

pub fn set_launch_at_login(enabled: bool) -> std::io::Result<()> {
    let r = if enabled {
        let exe = std::env::current_exe()?;
        let value: Vec<u16> = format!("\"{}\"", exe.display())
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `value` is a NUL-terminated UTF-16 buffer that outlives the call.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                (value.len() * 2) as u32,
            )
        }
    } else {
        // SAFETY: valid constant strings.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE) }
    };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(r.0 as i32))
    }
}

/// A user environment variable as saved in `HKCU\Environment` (by `setx` or the
/// Environment Variables dialog). Programs started before it was saved, such as
/// this app when launched from Explorer, do not have it in their environment.
pub fn user_env(name: &str) -> Option<String> {
    let name = HSTRING::from(name);
    let mut size = 0u32;
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    // SAFETY: valid strings; a size query with no output buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Environment"),
            &name,
            flags,
            None,
            None,
            Some(&mut size),
        )
    };
    if r != ERROR_SUCCESS || size < 2 {
        return None;
    }
    let mut buf = vec![0u16; size as usize / 2 + 1];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `bytes` bytes and outlives the call.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Environment"),
            &name,
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

pub fn open_path(path: &Path) {
    let target = HSTRING::from(path.as_os_str());
    // SAFETY: valid strings; ShellExecuteW only reads them.
    unsafe {
        ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL);
    }
}

/// Seconds to add to UTC to get local time.
pub fn utc_offset_secs() -> i32 {
    let mut tzi = TIME_ZONE_INFORMATION::default();
    // SAFETY: `tzi` is a valid out pointer.
    let kind = unsafe { GetTimeZoneInformation(&mut tzi) };
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    let extra = if kind == TIME_ZONE_ID_DAYLIGHT {
        tzi.DaylightBias
    } else {
        tzi.StandardBias
    };
    -(tzi.Bias + extra) * 60
}

pub fn font_specs() -> FontSet {
    let fonts = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()) + r"\Fonts\";
    let f = |name: &str| FontSpec::new(format!("{fonts}{name}"), 0, None);
    FontSet {
        regular: vec![f("segoeui.ttf"), f("arial.ttf")],
        semibold: vec![f("seguisb.ttf"), f("segoeuib.ttf"), f("arialbd.ttf")],
        bold: vec![f("segoeuib.ttf"), f("arialbd.ttf")],
        mono: vec![f("CascadiaMono.ttf"), f("consola.ttf"), f("cour.ttf")],
    }
}

/// A Yes/No question. Returns true for Yes.
pub fn confirm(title: &str, message: &str, _ok_label: &str) -> bool {
    use ::windows::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
    };
    // SAFETY: valid strings; the call blocks until the user answers.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            &HSTRING::from(title),
            MB_YESNO | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDYES
    }
}

/// An information or error message with an OK button.
pub fn alert(title: &str, message: &str) {
    use ::windows::Win32::UI::WindowsAndMessaging::{
        MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
    };
    // SAFETY: valid strings.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            &HSTRING::from(title),
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
        );
    }
}

/// Runs an interactive command (e.g. `kiro-cli login`) in its own console window,
/// which closes when the command ends.
pub fn run_in_terminal(program: &Path, args: &[&str], _data_dir: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
}

/// The short (8.3) form of an existing path, if the volume keeps short names and
/// the short form has no spaces left.
pub fn short_path(path: &Path) -> Option<String> {
    use ::windows::Win32::Storage::FileSystem::GetShortPathNameW;
    let long = HSTRING::from(path.as_os_str());
    let mut buf = vec![0u16; 1024];
    // SAFETY: `long` is NUL-terminated; the buffer length is passed.
    let n = unsafe { GetShortPathNameW(&long, Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let s = String::from_utf16(&buf[..n]).ok()?;
    (!s.contains(' ')).then_some(s)
}
