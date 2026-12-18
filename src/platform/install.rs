//! Installing the app on this computer.
//!
//! TG Monitor ships as one file (Windows `.exe`) or one bundle (macOS `.app`) that
//! runs from wherever it was unpacked, often the Downloads folder. Installing copies
//! it to the usual place for per-user apps and starts the copy:
//!
//! * Windows: `%LOCALAPPDATA%\Programs\TG Monitor\tg-monitor.exe`, a Start menu
//!   shortcut, and an entry in Settings › Apps (so it can be uninstalled there).
//! * macOS: `/Applications/TG Monitor.app` (`~/Applications` when `/Applications`
//!   is not writable), without the quarantine flag of the download.
//!
//! The installed copy is started with [`INSTALLED_ARG`] and then turns on launch at
//! login for itself. Settings and history stay in the data folder, which does not move.

use std::path::{Path, PathBuf};

/// Passed to the installed copy on its first start.
pub const INSTALLED_ARG: &str = "--installed";
/// Windows: removes the installed copy (Settings › Apps runs this).
pub const UNINSTALL_ARG: &str = "--uninstall";

pub const APP_NAME: &str = "TG Monitor";

/// Where this copy of the app runs from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// In its installed place (or, on macOS, in an Applications folder).
    Installed,
    /// Somewhere else: `source` (the `.exe` or `.app`) can be installed to `target`.
    Portable { source: PathBuf, target: PathBuf },
    /// Not a packaged app (a development build, or an exe outside a bundle on macOS).
    Unsupported,
}

impl Placement {
    pub fn can_install(&self) -> bool {
        matches!(self, Placement::Portable { .. })
    }
}

/// Windows: the install folder, from `%LOCALAPPDATA%`.
pub fn windows_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("Programs").join(APP_NAME)
}

/// Windows: where `exe` runs from, given `%LOCALAPPDATA%`. Paths compare without case.
pub fn windows_placement(exe: &Path, local_app_data: Option<&Path>) -> Placement {
    let Some(base) = local_app_data else {
        return Placement::Unsupported;
    };
    let target = windows_dir(base).join("tg-monitor.exe");
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    if norm(exe) == norm(&target) {
        Placement::Installed
    } else {
        Placement::Portable {
            source: exe.to_path_buf(),
            target,
        }
    }
}

/// macOS: the `.app` bundle that holds `exe` (`X.app/Contents/MacOS/x`).
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let is_app = bundle.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"));
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && is_app).then(|| bundle.to_path_buf())
}

/// macOS: where `exe` runs from. A bundle in `/Applications` or `~/Applications`
/// (under any name) counts as installed: the user put it there.
pub fn mac_placement(exe: &Path, home: Option<&Path>, system_apps_writable: bool) -> Placement {
    let Some(bundle) = bundle_of(exe) else {
        return Placement::Unsupported;
    };
    let system_apps = PathBuf::from("/Applications");
    let user_apps = home.map(|h| h.join("Applications"));
    let parent = bundle.parent().map(Path::to_path_buf);
    if parent.as_ref() == Some(&system_apps) || (parent.is_some() && parent == user_apps) {
        return Placement::Installed;
    }
    let dir = match (system_apps_writable, user_apps) {
        (true, _) => system_apps,
        (false, Some(user)) => user,
        (false, None) => return Placement::Unsupported,
    };
    Placement::Portable {
        source: bundle,
        target: dir.join(format!("{APP_NAME}.app")),
    }
}

/// Where this running copy is.
pub fn current() -> Placement {
    if cfg!(debug_assertions) {
        return Placement::Unsupported;
    }
    let Ok(exe) = std::env::current_exe() else {
        return Placement::Unsupported;
    };
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    imp::placement(&exe)
}

/// The folder the app is installed to, for messages.
pub fn target_folder(target: &Path) -> String {
    target.parent().map(|d| d.display().to_string()).unwrap_or_default()
}

/// Copies the app to `target`, replacing an older installed copy. Returns the
/// command that starts the installed copy, to run once this one has exited.
pub fn install(source: &Path, target: &Path) -> std::io::Result<std::process::Command> {
    imp::install(source, target)
}

#[cfg(windows)]
mod imp {
    use std::path::{Path, PathBuf};

    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW,
        RegDeleteTreeW, RegSetValueExW,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface, PCWSTR};

    use super::{APP_NAME, Placement, UNINSTALL_ARG};

    const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\TGMonitor";

    fn local_app_data() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }

    pub fn placement(exe: &Path) -> Placement {
        super::windows_placement(exe, local_app_data().as_deref())
    }

    fn start_menu_link() -> Option<PathBuf> {
        let appdata = std::env::var_os("APPDATA").filter(|v| !v.is_empty())?;
        Some(
            PathBuf::from(appdata)
                .join(r"Microsoft\Windows\Start Menu\Programs")
                .join(format!("{APP_NAME}.lnk")),
        )
    }

    pub fn install(source: &Path, target: &Path) -> std::io::Result<std::process::Command> {
        let dir = target
            .parent()
            .ok_or_else(|| std::io::Error::other("no install folder"))?;
        std::fs::create_dir_all(dir)?;
        // Copy beside the target, then swap: a failed copy leaves the old one working.
        let fresh = target.with_extension("exe.new");
        std::fs::copy(source, &fresh)?;
        let old = target.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        if target.exists() {
            std::fs::rename(target, &old)?;
        }
        if let Err(e) = std::fs::rename(&fresh, target) {
            let _ = std::fs::rename(&old, target);
            return Err(e);
        }
        let _ = std::fs::remove_file(&old);

        if let Some(link) = start_menu_link()
            && let Err(e) = create_shortcut(&link, target)
        {
            tracing::warn!("cannot add the Start menu shortcut: {e}");
        }
        if let Err(e) = register_uninstall(target, dir) {
            tracing::warn!("cannot add TG Monitor to Settings > Apps: {e}");
        }
        let mut cmd = std::process::Command::new(target);
        cmd.arg(super::INSTALLED_ARG);
        Ok(cmd)
    }

    fn create_shortcut(link: &Path, target: &Path) -> windows::core::Result<()> {
        // SAFETY: COM is initialized for this thread for the duration of the calls,
        // and every string outlives the call that uses it.
        unsafe {
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let result = (|| {
                let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                shell_link.SetPath(&HSTRING::from(target.as_os_str()))?;
                if let Some(dir) = target.parent() {
                    shell_link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
                }
                shell_link.SetDescription(&HSTRING::from("Floating widget for AI coding agents"))?;
                let file: IPersistFile = shell_link.cast()?;
                file.Save(&HSTRING::from(link.as_os_str()), true)
            })();
            if init.is_ok() {
                CoUninitialize();
            }
            result
        }
    }

    fn set_string(key: HKEY, name: &str, value: &str) {
        let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `data` is a NUL-terminated UTF-16 buffer that outlives the call.
        unsafe {
            let bytes = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2);
            let _ = RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(bytes));
        }
    }

    fn set_dword(key: HKEY, name: &str, value: u32) {
        // SAFETY: a 4-byte value that outlives the call.
        unsafe {
            let _ = RegSetValueExW(key, &HSTRING::from(name), None, REG_DWORD, Some(&value.to_le_bytes()));
        }
    }

    /// Lists the app in Settings › Apps, with Uninstall running `tg-monitor --uninstall`.
    fn register_uninstall(exe: &Path, dir: &Path) -> std::io::Result<()> {
        let mut key = HKEY::default();
        // SAFETY: valid strings; `key` is closed below.
        let r = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(UNINSTALL_KEY),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut key,
                None,
            )
        };
        if r.is_err() {
            return Err(std::io::Error::from_raw_os_error(r.0 as i32));
        }
        let exe_s = exe.display().to_string();
        set_string(key, "DisplayName", APP_NAME);
        set_string(key, "DisplayVersion", env!("CARGO_PKG_VERSION"));
        set_string(key, "DisplayIcon", &exe_s);
        set_string(key, "InstallLocation", &dir.display().to_string());
        set_string(key, "UninstallString", &format!("\"{exe_s}\" {UNINSTALL_ARG}"));
        set_dword(key, "NoModify", 1);
        set_dword(key, "NoRepair", 1);
        // SAFETY: `key` was opened above.
        unsafe {
            let _ = RegCloseKey(key);
        }
        Ok(())
    }

    /// Removes the shortcut, the Settings › Apps entry and launch at login, then
    /// deletes the install folder once this process has exited.
    pub fn uninstall() {
        if let Some(link) = start_menu_link() {
            let _ = std::fs::remove_file(link);
        }
        // SAFETY: valid constant strings.
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
        }
        let _ = crate::platform::system::set_launch_at_login(false);
        let Some(dir) = local_app_data().map(|d| super::windows_dir(&d)) else {
            return;
        };
        // The running exe cannot delete itself: a hidden cmd waits a moment, then does.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = format!("ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display());
        let _ = std::process::Command::new("cmd")
            .arg("/c")
            .raw_arg(script)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::Path;

    use super::Placement;

    pub fn placement(exe: &Path) -> Placement {
        let writable = {
            let path = std::ffi::CString::new("/Applications").expect("no NUL");
            // SAFETY: a valid C string.
            unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
        };
        super::mac_placement(exe, crate::platform::home_dir().as_deref(), writable)
    }

    fn run(cmd: &mut std::process::Command) -> std::io::Result<()> {
        let out = cmd.output()?;
        if out.status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(
                String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            ))
        }
    }

    pub fn install(source: &Path, target: &Path) -> std::io::Result<std::process::Command> {
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Copy beside the target, then swap, so a failed copy leaves the old app.
        let fresh = target.with_extension("app.new");
        let _ = std::fs::remove_dir_all(&fresh);
        // `ditto` keeps the bundle's signature, symlinks and extended attributes.
        run(std::process::Command::new("/usr/bin/ditto").arg(source).arg(&fresh))?;
        // The user chose to install it, so the copy does not need the download's
        // quarantine flag (which would start it from a random read-only folder).
        let _ = run(std::process::Command::new("/usr/bin/xattr")
            .args(["-dr", "com.apple.quarantine"])
            .arg(&fresh));
        if target.exists() {
            std::fs::remove_dir_all(target)?;
        }
        std::fs::rename(&fresh, target)?;
        let mut cmd = std::process::Command::new("/usr/bin/open");
        cmd.arg("-n").arg(target).args(["--args", super::INSTALLED_ARG]);
        Ok(cmd)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use std::path::Path;

    use super::Placement;

    pub fn placement(_exe: &Path) -> Placement {
        Placement::Unsupported
    }

    pub fn install(_source: &Path, _target: &Path) -> std::io::Result<std::process::Command> {
        Err(std::io::Error::other("installing is supported on Windows and macOS"))
    }
}

#[cfg(windows)]
pub use imp::uninstall;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_placement_by_path() {
        let base = Path::new(r"C:\Users\a\AppData\Local");
        let target = windows_dir(base).join("tg-monitor.exe");
        assert_eq!(
            windows_placement(
                Path::new(r"c:\users\A\appdata\local\Programs\TG Monitor\TG-MONITOR.EXE"),
                Some(base)
            ),
            Placement::Installed,
            "case does not matter"
        );
        let downloaded = Path::new(r"C:\Users\a\Downloads\tg-monitor-windows-x64.exe");
        assert_eq!(
            windows_placement(downloaded, Some(base)),
            Placement::Portable {
                source: downloaded.to_path_buf(),
                target,
            }
        );
        assert_eq!(windows_placement(downloaded, None), Placement::Unsupported);
    }

    #[test]
    fn mac_bundle_and_placement() {
        let home = Path::new("/Users/a");
        let exe = |bundle: &str| PathBuf::from(bundle).join("Contents/MacOS/tg-monitor");
        assert_eq!(
            bundle_of(&exe("/Users/a/Downloads/x.app")),
            Some(PathBuf::from("/Users/a/Downloads/x.app"))
        );
        assert_eq!(bundle_of(Path::new("/usr/local/bin/tg-monitor")), None);

        assert_eq!(
            mac_placement(&exe("/Applications/Whatever.app"), Some(home), true),
            Placement::Installed
        );
        assert_eq!(
            mac_placement(&exe("/Users/a/Applications/TG Monitor.app"), Some(home), false),
            Placement::Installed
        );
        let translocated = "/private/var/folders/xy/T/AppTranslocation/1234/d/tg-monitor-macos-arm64.app";
        assert_eq!(
            mac_placement(&exe(translocated), Some(home), true),
            Placement::Portable {
                source: PathBuf::from(translocated),
                target: PathBuf::from("/Applications/TG Monitor.app"),
            }
        );
        assert_eq!(
            mac_placement(&exe("/Users/a/Downloads/x.app"), Some(home), false),
            Placement::Portable {
                source: PathBuf::from("/Users/a/Downloads/x.app"),
                target: PathBuf::from("/Users/a/Applications/TG Monitor.app"),
            }
        );
        assert_eq!(
            mac_placement(Path::new("/Users/a/code/target/release/tg-monitor"), Some(home), true),
            Placement::Unsupported
        );
    }
}
