//! Connecting Claude Code's status line to AI Monitor, at the user's request.
//!
//! Claude Code passes rate-limit data only to its `statusLine` command, so usage
//! needs one entry in `~/.claude/settings.json`. This module adds or removes that
//! entry, and only when the user clicks Connect / Disconnect and confirms:
//! - it changes nothing but the `statusLine` key, and keeps the other keys in order;
//! - it saves the original file first (`settings.json.ai-monitor-backup`);
//! - an existing status line keeps working: its command is saved and run by the bridge,
//!   which shows its output as before.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::storage::settings::write_atomic;

/// The previous status line command, run by the bridge after recording usage.
pub const CHAIN_FILE: &str = "claude-statusline-chain.txt";
const BACKUP_SUFFIX: &str = "ai-monitor-backup";

/// `$CLAUDE_CONFIG_DIR/settings.json`, else `~/.claude/settings.json`.
pub fn settings_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("settings.json"));
    }
    crate::platform::home_dir().map(|h| h.join(".claude").join("settings.json"))
}

/// The status line command that runs this executable's bridge. The path is quoted
/// and uses `/` so the same command works in Git Bash, sh and cmd.
pub fn bridge_command(exe: &Path) -> String {
    let path = exe.display().to_string().replace('\\', "/");
    format!("\"{path}\" statusline")
}

fn is_bridge_command(command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    c.contains("ai-monitor") && c.contains("statusline")
}

fn current_command(settings: &Value) -> Option<&str> {
    settings.get("statusLine")?.get("command")?.as_str()
}

/// Whether Claude Code's settings already run the bridge.
pub fn is_connected(settings_file: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(settings_file) else {
        return false;
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| current_command(&v).map(is_bridge_command))
        .unwrap_or(false)
}

fn read_settings(path: &Path) -> Result<(Option<String>, Map<String, Value>), String> {
    match std::fs::read_to_string(path) {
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
    if previous.as_deref().is_some_and(is_bridge_command) {
        return Ok(());
    }
    let chain = data_dir.join(CHAIN_FILE);
    match previous.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(prev) => {
            write_atomic(&chain, prev.as_bytes()).map_err(|e| format!("cannot save previous command: {e}"))?
        }
        None => {
            let _ = std::fs::remove_file(&chain);
        }
    }
    let mut line = match map.remove("statusLine") {
        Some(Value::Object(obj)) => obj,
        _ => Map::new(),
    };
    line.insert("type".into(), Value::from("command"));
    line.insert("command".into(), Value::from(bridge_command(exe)));
    map.insert("statusLine".into(), Value::Object(line));
    write_settings(settings_file, original.as_deref(), map)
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
        let dir = std::env::temp_dir().join(format!("ai-monitor-connect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
        connect(&file, Path::new("/opt/AI Monitor/ai-monitor"), &dir).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["model"], "opus");
        assert_eq!(v["permissions"]["allow"][0], "Bash(ls)");
        assert_eq!(v["statusLine"]["type"], "command");
        assert_eq!(v["statusLine"]["command"], "\"/opt/AI Monitor/ai-monitor\" statusline");
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["model", "permissions", "theme", "statusLine"]);
        assert!(is_connected(&file));
        assert!(dir.join("settings.json.ai-monitor-backup").exists());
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
        connect(&file, Path::new("C:\\Tools\\ai-monitor.exe"), &dir).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["statusLine"]["command"], "\"C:/Tools/ai-monitor.exe\" statusline");
        assert_eq!(v["statusLine"]["padding"], 0);
        assert_eq!(
            std::fs::read_to_string(dir.join(CHAIN_FILE)).unwrap(),
            "~/.claude/line.sh"
        );

        // Connecting twice changes nothing.
        connect(&file, Path::new("C:\\Tools\\ai-monitor.exe"), &dir).unwrap();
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
        connect(&file, Path::new("/usr/local/bin/ai-monitor"), &dir).unwrap();
        assert!(is_connected(&file));
        disconnect(&file, &dir).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(v.get("statusLine").is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn invalid_json_is_left_untouched() {
        let dir = temp("bad");
        let file = dir.join("settings.json");
        std::fs::write(&file, "{ // comment\n}").unwrap();
        assert!(connect(&file, Path::new("/x/ai-monitor"), &dir).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ // comment\n}");
        std::fs::remove_dir_all(dir).ok();
    }
}
