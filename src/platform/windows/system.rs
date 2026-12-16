//! Windows system integration: paths, autostart (HKCU Run key), shell open, time zone, fonts.

use std::path::{Path, PathBuf};

use ::windows::Win32::Foundation::ERROR_SUCCESS;
use ::windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use ::windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use ::windows::Win32::UI::Shell::ShellExecuteW;
use ::windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use ::windows::core::{HSTRING, w};

use crate::ui::text::FontSpec;

const RUN_KEY: ::windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE: ::windows::core::PCWSTR = w!("RustAIMonitor");

/// `%APPDATA%\RustAIMonitor`
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("RustAIMonitor")
}

/// The working set reported by `sysinfo` is what Task Manager shows, so no override is needed.
pub fn self_memory_bytes() -> Option<u64> {
    None
}

pub fn is_launch_at_login() -> bool {
    let mut size = 0u32;
    // SAFETY: valid constant strings; a size query with no output buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    r == ERROR_SUCCESS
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

pub fn font_specs() -> (Vec<FontSpec>, Vec<FontSpec>) {
    let fonts = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()) + r"\Fonts\";
    let f = |name: &str| FontSpec::new(format!("{fonts}{name}"), 0, None);
    (
        vec![f("segoeui.ttf"), f("arial.ttf")],
        vec![f("seguisb.ttf"), f("segoeuib.ttf"), f("arialbd.ttf")],
    )
}
