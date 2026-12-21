//! Connecting Claude Code's status line to TG Monitor, at the user's request.
//!
//! Claude Code passes rate-limit data only to its `statusLine` command, so usage
//! needs one entry in `~/.claude/settings.json`. This module adds or removes that
//! entry, and only when the user clicks Connect / Disconnect and confirms:
//! - it changes nothing but the `statusLine` key, and keeps the other keys in order;
//! - it saves the original file first (`settings.json.tg-monitor-backup`);
//! - an existing status line keeps working: its command is saved and run by the bridge,
//!   which shows its output as before.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::storage::settings::write_atomic;

/// The previous status line command, run by the bridge after recording usage.
pub const CHAIN_FILE: &str = "claude-statusline-chain.txt";
const BACKUP_SUFFIX: &str = "tg-monitor-backup";

/// `$CLAUDE_CONFIG_DIR/settings.json`, else `~/.claude/settings.json`.
pub fn settings_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("settings.json"));
    }
    crate::platform::home_dir().map(|h| h.join(".claude").join("settings.json"))
}

/// The status line command that runs this executable's bridge.
///
/// On Windows, Claude Code runs it through Git Bash, or through PowerShell when
/// Git Bash is absent. A bare path with `/` runs in both (and in cmd and sh); a
/// quoted path does not run in PowerShell, which reads it as a string. So the
/// path is left bare when it can be: on Windows a path with spaces is replaced
/// by its short (8.3) form when the volume has one. Only otherwise is it quoted.
pub fn bridge_command(exe: &Path) -> String {
    let path = command_path(exe);
    if path
        .chars()
        .any(|c| c.is_whitespace() || "\"'`$&|;<>()^%!#".contains(c))
    {
        format!("\"{path}\" statusline")
    } else {
        format!("{path} statusline")
    }
}

fn command_path(exe: &Path) -> String {
    let full = exe.display().to_string();
    #[cfg(target_os = "windows")]
    let full = if full.contains(' ') {
        crate::platform::system::short_path(exe).unwrap_or(full)
    } else {
        full
    };
    full.replace('\\', "/")
}

/// A bridge command of this app, under its current or its former name (`ai-monitor`),
/// also in the short (8.3) form Windows gives a path with spaces
/// (`.../TGMONI~1/TG-MON~1.EXE statusline`), or naming this very executable.
pub fn is_bridge_command(command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    if !c.contains("statusline") {
        return false;
    }
    if ["tg-monitor", "ai-monitor", "tg-mon~", "ai-mon~", "tgmoni~"]
        .iter()
        .any(|n| c.contains(n))
    {
        return true;
    }
    // The program part, quoted or bare, is this executable under another spelling.
    let t = command.trim();
    let program = match t.strip_prefix('"') {
        Some(rest) => rest.split('"').next(),
        None => t.split_whitespace().next(),
    };
    let same = |a: &Path, b: &Path| match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    match (program, std::env::current_exe()) {
        (Some(p), Ok(exe)) => same(Path::new(p), &exe),
        _ => false,
    }
}

/// The chain file must hold the user's own command. One holding a bridge of this
/// app would make every bridge run start another, without end: it is removed.
/// Returns whether it was.
pub fn drop_bridge_chain(data_dir: &Path) -> bool {
    let chain = data_dir.join(CHAIN_FILE);
    match std::fs::read_to_string(&chain) {
        Ok(c) if is_bridge_command(&c) => std::fs::remove_file(&chain).is_ok(),
        _ => false,
    }
}

fn current_command(settings: &Value) -> Option<&str> {
    settings.get("statusLine")?.get("command")?.as_str()
}

/// The file's text without a UTF-8 byte order mark, which Windows editors and
/// PowerShell 5 add and JSON parsers reject.
fn read_text(path: &Path) -> std::io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    Ok(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}

fn read_command(settings_file: &Path) -> Option<String> {
    let text = read_text(settings_file).ok()?;
    let v = serde_json::from_str::<Value>(&text).ok()?;
    current_command(&v).map(str::to_owned)
}

/// Whether Claude Code's settings run a bridge of this app (any copy of it).
pub fn is_connected(settings_file: &Path) -> bool {
    read_command(settings_file).is_some_and(|c| is_bridge_command(&c))
}

/// Whether Claude Code's settings run the bridge of this very executable. A bridge
/// that points at another copy (moved, or the older AI Monitor build) is not.
pub fn is_connected_to(settings_file: &Path, exe: &Path) -> bool {
    read_command(settings_file).is_some_and(|c| c.trim() == bridge_command(exe))
}

fn read_settings(path: &Path) -> Result<(Option<String>, Map<String, Value>), String> {
    match read_text(path) {
        Ok(text) if text.trim().is_empty() => Ok((Some(text), Map::new())),
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => Ok((Some(text), map)),
            Ok(_) => Err(format!("{} is not a JSON object", path.display())),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, Map::new())),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn write_settings(path: &Path, original: Option<&str>, map: Map<String, Value>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    if let Some(original) = original {
        let backup = path.with_extension(format!("json.{BACKUP_SUFFIX}"));
        std::fs::write(&backup, original).map_err(|e| format!("cannot write backup {}: {e}", backup.display()))?;
    }
    let mut json = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    json.push('\n');
    write_atomic(path, json.as_bytes()).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Adds the bridge as Claude Code's status line. A previous status line command is
/// saved to `data_dir/CHAIN_FILE` and keeps running through the bridge.
pub fn connect(settings_file: &Path, exe: &Path, data_dir: &Path) -> Result<(), String> {
    let (original, mut map) = read_settings(settings_file)?;
    let previous = current_command(&Value::Object(map.clone())).map(str::to_owned);
    let wanted = bridge_command(exe);
    if previous.as_deref().map(str::trim) == Some(wanted.as_str()) {
        return Ok(());
    }
    let chain = data_dir.join(CHAIN_FILE);
    // Another copy's bridge is replaced, never chained: the chain file already
    // holds the user's own command, if they had one.
    let own_previous = previous.as_deref().filter(|c| !is_bridge_command(c));
    match own_previous.map(str::trim).filter(|c| !c.is_empty()) {
        Some(prev) => {
            write_atomic(&chain, prev.as_bytes()).map_err(|e| format!("cannot save previous command: {e}"))?
        }
        None if previous.is_none() => {
            let _ = std::fs::remove_file(&chain);
        }
        None => {}
    }
    drop_bridge_chain(data_dir);
    let mut line = match map.remove("statusLine") {
        Some(Value::Object(obj)) => obj,
        _ => Map::new(),
    };
    line.insert("type".into(), Value::from("command"));
    line.insert("command".into(), Value::from(wanted));
    map.insert("statusLine".into(), Value::Object(line));
    write_settings(settings_file, original.as_deref(), map)
}

/// When Claude Code runs the bridge of another copy of this app (an older
/// version unpacked elsewhere, or a moved one), points it at this executable.
/// The user connected once already; only the path in that same command changes.
/// Returns whether the file was changed.
pub fn repoint(settings_file: &Path, exe: &Path, data_dir: &Path) -> Result<bool, String> {
    drop_bridge_chain(data_dir);
    if !is_connected(settings_file) || is_connected_to(settings_file, exe) {
        return Ok(false);
    }
    connect(settings_file, exe, data_dir).map(|()| true)
}

/// Removes the bridge: restores the previous status line command, or removes the
/// status line if there was none.
pub fn disconnect(settings_file: &Path, data_dir: &Path) -> Result<(), String> {
    let (original, mut map) = read_settings(settings_file)?;
    if !current_command(&Value::Object(map.clone())).is_some_and(is_bridge_command) {
        return Ok(());
    }
    let chain = data_dir.join(CHAIN_FILE);
    match std::fs::read_to_string(&chain).ok().filter(|c| !c.trim().is_empty()) {
        Some(prev) => {
            if let Some(Value::Object(line)) = map.get_mut("statusLine") {
                line.insert("command".into(), Value::from(prev.trim()));
            }
        }
        None => {
            map.remove("statusLine");
        }
    }
    write_settings(settings_file, original.as_deref(), map)?;
    let _ = std::fs::remove_file(chain);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tg-monitor-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn short_windows_paths_are_bridges() {
        assert!(is_bridge_command(
            "C:/Users/me/AppData/Local/Programs/TGMONI~1/TG-MON~1.EXE statusline"
        ));
        assert!(is_bridge_command(
            "\"C:/Program Files/TG Monitor/tg-monitor.exe\" statusline"
        ));
        assert!(!is_bridge_command("bash ~/.claude/statusline.sh"));
        assert!(!is_bridge_command("C:/Tools/TG-MON~1.EXE --scan"));
    }

    #[test]
    fn a_chain_to_a_bridge_is_dropped() {
        let dir = temp("chainloop");
        let file = dir.join("settings.json");
        let chain = dir.join(CHAIN_FILE);
        // Connected from a copy whose short path was not seen as a bridge: the
        // installed copy's bridge ended up in the chain file.
        std::fs::write(
            &chain,
            "C:/Users/me/AppData/Local/Programs/TGMONI~1/TG-MON~1.EXE statusline",
        )
        .unwrap();
        std::fs::write(
            &file,
            r#"{"statusLine":{"type":"command","command":"C:/Downloads/tg-monitor.exe statusline"}}"#,
        )
        .unwrap();
        let exe = Path::new("C:/Users/me/AppData/Local/Programs/TGMonitor/tg-monitor.exe");
        assert!(repoint(&file, exe, &dir).unwrap());
        assert!(!chain.exists(), "a bridge is never chained");
        // The user's own command stays.
        std::fs::write(&chain, "bash ~/.claude/statusline.sh").unwrap();
        assert!(!drop_bridge_chain(&dir));
        assert!(chain.exists());
    }

    #[test]
    fn connect_keeps_other_settings_and_order() {
        let dir = temp("keep");
        let file = dir.join("settings.json");
        std::fs::write(
            &file,
            r#"{"model":"opus","permissions":{"allow":["Bash(ls)"]},"theme":"dark"}"#,
        )
        .unwrap();
        connect(&file, Path::new("/opt/TG Monitor/tg-monitor"), &dir).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["model"], "opus");
        assert_eq!(v["permissions"]["allow"][0], "Bash(ls)");
        assert_eq!(v["statusLine"]["type"], "command");
        assert_eq!(v["statusLine"]["command"], "\"/opt/TG Monitor/tg-monitor\" statusline");
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["model", "permissions", "theme", "statusLine"]);
        assert!(is_connected(&file));
        assert!(dir.join("settings.json.tg-monitor-backup").exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn previous_status_line_is_chained_and_restored() {
        let dir = temp("chain");
        let file = dir.join("settings.json");
        std::fs::write(
            &file,
            r#"{"statusLine":{"type":"command","command":"~/.claude/line.sh","padding":0}}"#,
        )
        .unwrap();
        connect(&file, Path::new("C:\\Tools\\tg-monitor.exe"), &dir).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["statusLine"]["command"], "C:/Tools/tg-monitor.exe statusline");
        assert_eq!(v["statusLine"]["padding"], 0);
        assert_eq!(
            std::fs::read_to_string(dir.join(CHAIN_FILE)).unwrap(),
            "~/.claude/line.sh"
        );

        // Connecting twice changes nothing.
        connect(&file, Path::new("C:\\Tools\\tg-monitor.exe"), &dir).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join(CHAIN_FILE)).unwrap(),
            "~/.claude/line.sh"
        );

        disconnect(&file, &dir).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["statusLine"]["command"], "~/.claude/line.sh");
        assert!(!dir.join(CHAIN_FILE).exists());
        assert!(!is_connected(&file));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_file_is_created_and_disconnect_removes_the_key() {
        let dir = temp("new");
        let file = dir.join("sub").join("settings.json");
        connect(&file, Path::new("/usr/local/bin/tg-monitor"), &dir).unwrap();
        assert!(is_connected(&file));
        disconnect(&file, &dir).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(v.get("statusLine").is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_bridge_of_the_old_build_is_replaced_not_chained() {
        let dir = temp("old");
        let file = dir.join("settings.json");
        std::fs::write(dir.join(CHAIN_FILE), "~/.claude/line.sh").unwrap();
        std::fs::write(
            &file,
            r#"{"statusLine":{"type":"command","command":"\"C:/Old/ai-monitor.exe\" statusline"}}"#,
        )
        .unwrap();
        let exe = Path::new("C:\\Tools\\tg-monitor.exe");
        assert!(is_connected(&file));
        assert!(!is_connected_to(&file, exe));
        connect(&file, exe, &dir).unwrap();
        assert!(is_connected_to(&file, exe));
        assert_eq!(
            std::fs::read_to_string(dir.join(CHAIN_FILE)).unwrap(),
            "~/.claude/line.sh",
            "the user's own command is kept"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn another_copys_bridge_is_repointed_and_a_bom_is_read() {
        let dir = temp("repoint");
        let file = dir.join("settings.json");
        let exe = Path::new("C:\\New\\tg-monitor.exe");
        std::fs::write(&file, "\u{feff}{\"model\":\"opus\"}").unwrap();
        assert!(!repoint(&file, exe, &dir).unwrap(), "never connected: left alone");
        std::fs::write(
            &file,
            "\u{feff}{\"model\":\"opus\",\"statusLine\":{\"type\":\"command\",\"command\":\"C:/Old/tg-monitor.exe statusline\"}}",
        )
        .unwrap();
        assert!(is_connected(&file));
        assert!(repoint(&file, exe, &dir).unwrap());
        assert!(is_connected_to(&file, exe));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["model"], "opus");
        assert!(!repoint(&file, exe, &dir).unwrap(), "already this copy");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn invalid_json_is_left_untouched() {
        let dir = temp("bad");
        let file = dir.join("settings.json");
        std::fs::write(&file, "{ // comment\n}").unwrap();
        assert!(connect(&file, Path::new("/x/tg-monitor"), &dir).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ // comment\n}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn bridge_path_is_bare_when_it_can_be() {
        // Bare, so PowerShell runs it too; quoted only when the path has a space.
        assert_eq!(
            bridge_command(Path::new("/opt/tg/tg-monitor")),
            "/opt/tg/tg-monitor statusline"
        );
        assert_eq!(
            bridge_command(Path::new("/opt/TG Monitor/tg-monitor")),
            "\"/opt/TG Monitor/tg-monitor\" statusline"
        );
    }
}
