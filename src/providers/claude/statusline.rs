//! Claude Code statusLine bridge (`tg-monitor statusline`).
//!
//! Claude Code pipes a documented JSON payload to the configured `statusLine.command`
//! (<https://code.claude.com/docs/en/statusline>). For subscribers it includes
//! `rate_limits.five_hour` / `seven_day` with `used_percentage` (0–100) and
//! `resets_at` (Unix seconds), and optionally `spend_limit`.
//!
//! The bridge keeps only those fields, plus a timestamp and the Claude Code version.
//! It writes them atomically to the app data directory. The bridge never sees or
//! stores credentials, prompts, or transcripts.

use std::io::{Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const USAGE_FILE: &str = "claude-usage.json";
/// Written on every bridge run, with or without rate limits: when it ran, and
/// whether Claude Code sent limits. Lets the app tell "never ran" (the command
/// does not start) from "ran, but this sign-in has no plan limits".
pub const SEEN_FILE: &str = "claude-statusline-seen.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SeenRecord {
    pub at: i64,
    pub version: Option<String>,
    pub rate_limits: bool,
}
/// Upper bound for the stdin payload. The real payload is a few KB.
const MAX_INPUT: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateWindow {
    pub used_percentage: f64,
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpendLimit {
    pub used_percentage: f64,
    pub resets_at: Option<i64>,
    #[serde(default)]
    pub used_usd: Option<f64>,
    #[serde(default)]
    pub limit_usd: Option<f64>,
    #[serde(default)]
    pub period: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RateLimits {
    #[serde(default)]
    pub five_hour: Option<RateWindow>,
    #[serde(default)]
    pub seven_day: Option<RateWindow>,
    #[serde(default)]
    pub spend_limit: Option<SpendLimit>,
}

impl RateLimits {
    pub fn is_empty(&self) -> bool {
        self.five_hour.is_none() && self.seven_day.is_none() && self.spend_limit.is_none()
    }
}

/// The subset of the statusLine input we read.
#[derive(Debug, Deserialize, Default)]
pub struct StatusLineInput {
    #[serde(default)]
    pub rate_limits: Option<RateLimits>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub model: Option<Model>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Model {
    #[serde(default)]
    pub display_name: Option<String>,
}

/// What the bridge persists for the widget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeRecord {
    pub format: u32,
    /// Unix seconds when Claude Code produced the payload.
    pub updated_at: i64,
    pub claude_version: Option<String>,
    pub rate_limits: RateLimits,
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Returns a record only when the payload actually carries rate-limit data.
pub fn record_from_input(input: &StatusLineInput, now: i64) -> Option<BridgeRecord> {
    let limits = input.rate_limits.clone().filter(|l| !l.is_empty())?;
    Some(BridgeRecord {
        format: 1,
        updated_at: now,
        claude_version: input.version.clone(),
        rate_limits: limits,
    })
}

fn pct(w: &Option<RateWindow>) -> Option<String> {
    w.as_ref().map(|w| format!("{:.0}%", w.used_percentage))
}

/// The default status line text (when no `--chain` command is given).
pub fn default_status_text(input: &StatusLineInput) -> String {
    let mut parts = Vec::new();
    if let Some(name) = input.model.as_ref().and_then(|m| m.display_name.clone()) {
        parts.push(name);
    }
    if let Some(l) = &input.rate_limits {
        if let Some(p) = pct(&l.five_hour) {
            parts.push(format!("5h {p}"));
        }
        if let Some(p) = pct(&l.seven_day) {
            parts.push(format!("7d {p}"));
        }
    }
    parts.join(" · ")
}

/// Entry point of `tg-monitor statusline [--chain <command>]`.
/// It writes the bridge file, then prints the status line, or passes through
/// the output of the user's previous statusline command.
pub fn run(data_dir: &Path, args: &[String]) -> i32 {
    let mut raw = Vec::new();
    if std::io::stdin().take(MAX_INPUT).read_to_end(&mut raw).is_err() {
        return 1;
    }
    let input: StatusLineInput = serde_json::from_slice(&raw).unwrap_or_default();
    let seen = SeenRecord {
        at: now_secs(),
        version: input.version.clone(),
        rate_limits: input.rate_limits.as_ref().is_some_and(|l| !l.is_empty()),
    };
    if let Ok(json) = serde_json::to_vec(&seen) {
        let _ = crate::storage::settings::write_atomic(&data_dir.join(SEEN_FILE), &json);
    }
    if let Some(record) = record_from_input(&input, now_secs())
        && let Ok(json) = serde_json::to_vec(&record)
    {
        let _ = crate::storage::settings::write_atomic(&data_dir.join(USAGE_FILE), &json);
    }

    let chain = args
        .iter()
        .position(|a| a == "--chain")
        .map(|i| args[i + 1..].join(" "))
        // Set up by Connect: the user's previous status line command, saved to a file.
        .or_else(|| std::fs::read_to_string(data_dir.join(super::connect::CHAIN_FILE)).ok())
        .filter(|c| !c.trim().is_empty());
    let mut stdout = std::io::stdout().lock();
    match chain {
        Some(command) => match run_chained(&command, &raw) {
            Some(out) => {
                let _ = stdout.write_all(&out);
            }
            None => {
                let _ = writeln!(stdout, "{}", default_status_text(&input));
            }
        },
        None => {
            let _ = writeln!(stdout, "{}", default_status_text(&input));
        }
    }
    0
}

/// Runs the user's previous statusline command with the same stdin and returns its stdout.
fn run_chained(command: &str, stdin: &[u8]) -> Option<Vec<u8>> {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(windows) {
        // Claude Code on Windows runs commands with Git Bash, so a status line written
        // for it (e.g. `~/.claude/statusline.sh`) needs bash; cmd is the fallback.
        match windows_bash() {
            Some(bash) => {
                let mut c = Command::new(bash);
                c.args(["-c", command]);
                c
            }
            None => {
                let mut c = Command::new("cmd");
                c.args(["/C", command]);
                c
            }
        }
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .ok()?;
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(stdin);
    }
    let out = child.wait_with_output().ok()?;
    Some(out.stdout)
}

/// Git Bash: the path Claude Code is told to use, else Git for Windows' default location.
fn windows_bash() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(std::path::PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"].iter().find_map(|var| {
        let base = std::path::PathBuf::from(std::env::var_os(var)?);
        [
            base.join("Git").join("bin").join("bash.exe"),
            base.join("Programs").join("Git").join("bin").join("bash.exe"),
        ]
        .into_iter()
        .find(|p| p.is_file())
    })
}

/// The `statusLine` snippet the user adds to `~/.claude/settings.json`.
pub fn settings_snippet(exe: &Path) -> String {
    let value =
        serde_json::json!({ "statusLine": { "type": "command", "command": super::connect::bridge_command(exe) } });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC_EXAMPLE: &str = r#"{
        "session_id": "abc123", "version": "2.1.90",
        "model": { "id": "claude-opus-5-5", "display_name": "Opus" },
        "rate_limits": {
            "five_hour": { "used_percentage": 23.5, "resets_at": 1738425600 },
            "seven_day": { "used_percentage": 41.2, "resets_at": 1738857600 }
        },
        "transcript_path": "/secret/transcript.jsonl"
    }"#;

    #[test]
    fn parses_documented_payload() {
        let input: StatusLineInput = serde_json::from_str(DOC_EXAMPLE).unwrap();
        let rec = record_from_input(&input, 1_738_420_000).unwrap();
        assert_eq!(rec.rate_limits.five_hour.as_ref().unwrap().used_percentage, 23.5);
        assert_eq!(
            rec.rate_limits.seven_day.as_ref().unwrap().resets_at,
            Some(1_738_857_600)
        );
        assert_eq!(rec.claude_version.as_deref(), Some("2.1.90"));
        assert_eq!(default_status_text(&input), "Opus · 5h 24% · 7d 41%");
        // Only rate-limit data is persisted: nothing about sessions or transcripts.
        let json = serde_json::to_string(&rec).unwrap();
        assert!(!json.contains("transcript") && !json.contains("abc123"));
    }

    #[test]
    fn no_record_without_rate_limits() {
        let input: StatusLineInput = serde_json::from_str(r#"{"version":"2.1.0","rate_limits":{}}"#).unwrap();
        assert!(record_from_input(&input, 0).is_none());
        let input: StatusLineInput = serde_json::from_str(r#"{"model":{"display_name":"Sonnet"}}"#).unwrap();
        assert!(record_from_input(&input, 0).is_none());
        assert_eq!(default_status_text(&input), "Sonnet");
    }

    #[test]
    fn spend_limit_optional_fields() {
        let input: StatusLineInput = serde_json::from_str(
            r#"{"rate_limits":{"spend_limit":{"used_percentage":62.8,"resets_at":1740787200,"used_usd":314.12,"limit_usd":500,"period":"monthly"}}}"#,
        )
        .unwrap();
        let rec = record_from_input(&input, 1).unwrap();
        let s = rec.rate_limits.spend_limit.unwrap();
        assert_eq!(s.limit_usd, Some(500.0));
        assert_eq!(s.period.as_deref(), Some("monthly"));
    }

    #[test]
    fn snippet_quotes_paths_with_spaces() {
        let s = settings_snippet(Path::new("/Applications/TG Monitor.app/Contents/MacOS/tg-monitor"));
        assert!(s.contains(r#"\"/Applications/TG Monitor.app/Contents/MacOS/tg-monitor\" statusline"#));
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["statusLine"]["type"], "command");
    }
}
