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

/// A desktop app installed per user or machine-wide, e.g. `Programs\Kiro\Kiro.exe`.
pub fn app_installed(name: &str) -> bool {
    let exe = format!("{name}.exe");
    ["LOCALAPPDATA", "ProgramFiles"].iter().any(|var| {
        std::env::var_os(var).is_some_and(|base| {
            let base = PathBuf::from(base);
            base.join("Programs").join(name).join(&exe).is_file() || base.join(name).join(&exe).is_file()
        })
    })
}

/// TCP ports a process listens on (IPv4), from the system's connection table.
pub fn listening_ports(pid: u32) -> Vec<u16> {
    use ::windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use ::windows::Win32::Networking::WinSock::AF_INET;
    let mut size = 0u32;
    // SAFETY: first call asks for the size; the second fills a buffer of that size,
    // read only within the row count the table reports.
    unsafe {
        let _ = GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if size == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u8; size as usize + 256];
        if GetExtendedTcpTable(
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        ) != 0
        {
            return Vec::new();
        }
        let table = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
        let rows = std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
        let mut ports: Vec<u16> = rows
            .iter()
            .filter(|r| r.dwOwningPid == pid)
            .map(|r| u16::from_be(r.dwLocalPort as u16))
            .filter(|p| *p != 0)
            .collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }
}
