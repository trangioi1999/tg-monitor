// Release builds on Windows are GUI-subsystem executables (no console window).
// The `statusline` sub-command still works there: Claude Code passes redirected pipes,
// and those reach a GUI-subsystem process as its standard handles.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;

use tg_monitor::platform;

const HELP: &str = "\
TG Monitor: floating widget for AI coding agents

USAGE:
    tg-monitor                    Start the widget
    tg-monitor statusline [--chain <command>]
                                  Claude Code statusLine bridge (reads JSON on stdin)
    tg-monitor --bench <secs>     Run the widget, then print resource measurements as JSON
    tg-monitor --scan             Print detected agent processes and session counts as JSON
    tg-monitor --uninstall        Windows: remove the installed copy (Settings > Apps runs this)
    tg-monitor --version

ENVIRONMENT:
    TG_MONITOR_DATA_DIR           Override the data directory
";

fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("TG_MONITOR_DATA_DIR").or_else(|| std::env::var_os("AI_MONITOR_DATA_DIR")) {
        return PathBuf::from(dir);
    }
    let dir = platform::system::data_dir();
    tg_monitor::storage::migrate_data_dir(&dir, platform::system::LEGACY_DIR_NAME);
    dir
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data_dir = data_dir();
    match args.first().map(String::as_str) {
        Some("statusline") => std::process::exit(tg_monitor::providers::claude::statusline::run(&data_dir, &args[1..])),
        Some("--scan") => {
            let settings = tg_monitor::storage::settings::SettingsStore::new(&data_dir).load();
            let report = tg_monitor::core::scheduler::scan_report(&settings);
            println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        }
        Some("--version" | "-V") => println!("tg-monitor {}", env!("CARGO_PKG_VERSION")),
        Some("--uninstall") => std::process::exit(uninstall(&data_dir)),
        Some("--help" | "-h") => print!("{HELP}"),
        _ => {
            let bench = args
                .iter()
                .position(|a| a == "--bench")
                .map(|i| args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(20u64));
            std::process::exit(run(data_dir, bench));
        }
    }
}

/// Removes the installed copy: its shortcut, its Settings > Apps entry, launch at
/// login and Claude's status line bridge to it. The data folder is kept.
#[cfg(windows)]
fn uninstall(data_dir: &std::path::Path) -> i32 {
    use platform::system;
    use tg_monitor::providers::claude::connect;
    // A running widget holds the instance lock (and its exe, which cannot be deleted).
    if let Ok(lock) = std::fs::File::create(data_dir.join("instance.lock"))
        && lock.try_lock().is_err()
    {
        system::alert(
            "Uninstall TG Monitor",
            "TG Monitor is running. Quit it first (tray icon > Quit TG Monitor), then uninstall again.",
        );
        return 1;
    }
    if !system::confirm(
        "Uninstall TG Monitor",
        "Remove TG Monitor from this computer? Your settings and usage history stay in its data folder.",
        "Uninstall",
    ) {
        return 1;
    }
    if let (Some(file), Ok(exe)) = (connect::settings_path(), std::env::current_exe())
        && connect::is_connected_to(&file, &exe)
        && let Err(e) = connect::disconnect(&file, data_dir)
    {
        system::alert(
            "Uninstall TG Monitor",
            &format!("Claude's status line could not be restored: {e}"),
        );
    }
    platform::install::uninstall();
    0
}

#[cfg(not(windows))]
fn uninstall(_data_dir: &std::path::Path) -> i32 {
    eprintln!("To remove TG Monitor on macOS, quit it and move it from Applications to the Trash.");
    2
}

#[cfg(any(windows, target_os = "macos"))]
fn run(data_dir: PathBuf, bench: Option<u64>) -> i32 {
    platform::shell::run(data_dir, bench)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn run(_data_dir: PathBuf, _bench: Option<u64>) -> i32 {
    eprintln!("The widget runs on Windows and macOS. This build supports only `statusline`.");
    2
}
