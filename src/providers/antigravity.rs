//! Antigravity provider: session detection, plus quota from Antigravity's own
//! CLI, `agy usage`.
//!
//! `agy usage` (agy 1.5.22 or later) is the documented way for scripts to read
//! the quota of the account agy is signed in to. It prints one JSON envelope
//! (`--json`); it uses agy's own sign-in silently and never starts a login.
//! Google's terms restrict third parties from using Antigravity credentials or
//! its internal servers directly, so this provider does neither: it runs the
//! unmodified CLI and reads what it prints.
//!
//! The CLI is found as `ANTIGRAVITY_CLI_PATH`, `agy` on `PATH`, or the copy
//! that Zed downloads for its Antigravity agent (`antigravity-acp`). It runs
//! from the temp directory, with automatic updates off, at most every few
//! minutes. No quota is reported Unavailable, never guessed.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::cli::{CliJob, JobResult};
use super::http::{self, Job};
use super::{Descriptor, InstallHints, Provider, UsageContext};
use crate::core::state::{ProviderId, UsagePeriod, UsageSource, UsageState, UsageWindow};
use crate::monitor::process::MatchRules;

pub static DESCRIPTOR: Descriptor = Descriptor {
    id: ProviderId::Antigravity,
    display_name: "Antigravity",
    rules: MatchRules {
        // The IDE (`Antigravity.exe`, `Antigravity.app/Contents/MacOS/Electron`);
        // its helpers and language server are its children, so each window counts once.
        names: &["antigravity", "agy"],
        exe_contains: &["/antigravity.app/contents/macos/", "/antigravity-acp/"],
        script_contains: &[],
        exclude_exe_contains: &[],
    },
    install: InstallHints {
        commands: &["agy"],
        apps: &["Antigravity"],
        home_markers: &[".antigravity", ".gemini/antigravity", ".gemini/antigravity-cli"],
    },
};

pub const NO_CLI: &str = "Install the Antigravity CLI (agy) to see quota.";
const MIN_VERSION: (u32, u32, u32) = (1, 5, 22);
/// `agy usage` starts the CLI and asks Google; a few minutes apart is plenty.
const MIN_INTERVAL: Duration = Duration::from_secs(180);
const RUN_TIMEOUT: Duration = Duration::from_secs(45);
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);
const ENV: &[(&str, &str)] = &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")];

/// Zed's download folder for its Antigravity agent.
fn zed_registry() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Zed")
    } else if cfg!(target_os = "macos") {
        crate::platform::home_dir()?.join("Library/Application Support/Zed")
    } else {
        crate::platform::home_dir()?.join(".local/share/zed")
    };
    Some(base.join("external_agents").join("registry").join("antigravity-acp"))
}

/// The newest `cli_<os>_<arch>` (or `agy`) under `dir`, a few levels deep.
fn newest_cli_in(dir: &Path) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: u32, best: &mut Option<(SystemTime, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                if depth > 0 {
                    walk(&path, depth - 1, best);
                }
                continue;
            }
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            let stem = name.strip_suffix(".exe").unwrap_or(&name);
            if !(stem.starts_with("cli_") || stem == "agy") {
                continue;
            }
            let t = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(bt, _)| t > *bt) {
                *best = Some((t, path));
            }
        }
    }
    let mut best = None;
    walk(dir, 4, &mut best);
    best.map(|(_, p)| p)
}

fn find_cli() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ANTIGRAVITY_CLI_PATH").filter(|p| !p.is_empty()) {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    super::cli::locate("agy", None).or_else(|| zed_registry().and_then(|d| newest_cli_in(&d)))
}

/// First `x.y.z` in the text.
pub fn version_in(text: &str) -> Option<(u32, u32, u32)> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.')).find_map(|w| {
        let parts: Vec<u32> = w.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        match parts[..] {
            [a, b, c] => Some((a, b, c)),
            _ => None,
        }
    })
}

fn first_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    super::cli::strip_ansi(line).chars().take(70).collect()
}

fn run(cli: &Path, args: &[&str], timeout: Duration) -> Result<(String, String), String> {
    match CliJob::spawn_with(cli, args, ENV, timeout)
        .map_err(|e| e.to_string())?
        .wait()
    {
        JobResult::Finished { stdout, stderr, .. } => Ok((stdout, stderr)),
        JobResult::TimedOut => Err(format!("gave no answer in {} s", timeout.as_secs())),
        JobResult::Failed(e) => Err(e),
    }
}

fn fetch(now: SystemTime) -> UsageState {
    let Some(cli) = find_cli() else {
        return UsageState::Unavailable(NO_CLI.into());
    };
    // Older agy has no `usage` command; do not hand it arguments it could take
    // for something else.
    let version = match run(&cli, &["--version"], VERSION_TIMEOUT) {
        Ok((out, err)) => version_in(&out)
            .or_else(|| version_in(&err))
            .ok_or_else(|| first_line(&out)),
        Err(e) => return UsageState::Unavailable(format!("Antigravity CLI did not run: {}", first_line(&e))),
    };
    match version {
        Ok(v) if v >= MIN_VERSION => {}
        Ok((a, b, c)) => {
            return UsageState::Unavailable(format!(
                "Antigravity CLI {a}.{b}.{c} is too old for usage; update it to 1.5.22 or later."
            ));
        }
        Err(line) => return UsageState::Unavailable(format!("Unknown Antigravity CLI version: {line}")),
    }
    let mut said = String::new();
    for args in [&["usage", "--json"][..], &["usage", "--output-format", "json"][..]] {
        match run(&cli, args, RUN_TIMEOUT) {
            Ok((out, err)) => {
                if let Some(state) = parse_stdout(&out, now) {
                    return state;
                }
                said = first_line(if err.trim().is_empty() { &out } else { &err });
            }
            Err(e) => said = first_line(&e),
        }
    }
    tracing::warn!("agy usage printed no quota: {said}");
    UsageState::Unavailable(if said.is_empty() {
        "agy usage printed no quota.".into()
    } else {
        format!("agy usage printed no quota. It said: {said}")
    })
}

fn str_of<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v.get(*k)?.as_str()).filter(|s| !s.is_empty())
}

/// Label for a bucket from its group ("Gemini models") and window ("5h", "weekly").
fn label_of(group: &str, window: Option<&str>) -> (&'static str, UsagePeriod) {
    let g = group.to_ascii_lowercase();
    let family = if g.contains("gemini") {
        0
    } else if g.contains("claude") || g.contains("gpt") || g.contains("third") || g.contains("3p") {
        1
    } else {
        2
    };
    let (slot, period) = match window.map(str::to_ascii_lowercase).as_deref() {
        Some("5h") | Some("session") => (0, UsagePeriod::FiveHours),
        Some("weekly") | Some("week") => (1, UsagePeriod::Weekly),
        _ => (2, UsagePeriod::Other),
    };
    const LABELS: [[&str; 3]; 3] = [
        ["Gemini 5h", "Gemini week", "Gemini"],
        ["Claude/GPT 5h", "Claude/GPT week", "Claude/GPT"],
        ["5 hours", "Week", "Quota"],
    ];
    (LABELS[family][slot], period)
}

/// The `groups` of `agy usage --json`: in `command.data` of a successful
/// envelope, or at the top level.
fn groups_of(v: &Value) -> Option<&Vec<Value>> {
    if let Some(cmd) = v.get("command") {
        if v.get("status").and_then(Value::as_str) != Some("SUCCESS")
            || cmd.get("name").and_then(Value::as_str) != Some("usage")
        {
            return None;
        }
        return cmd.get("data")?.get("groups")?.as_array();
    }
    v.get("groups")?.as_array()
}

pub fn parse(v: &Value, now: SystemTime) -> Option<UsageState> {
    let groups = groups_of(v)?;
    let mut windows: Vec<UsageWindow> = Vec::new();
    for g in groups {
        let group = str_of(g, &["name", "displayName"]).unwrap_or("");
        for b in g.get("buckets").and_then(Value::as_array).into_iter().flatten() {
            if b.get("disabled").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(remaining) = ["remaining_fraction", "remainingFraction"]
                .iter()
                .find_map(|k| b.get(*k)?.as_f64())
                .filter(|f| f.is_finite() && (0.0..=1.0).contains(f))
            else {
                continue;
            };
            let (label, period) = label_of(group, str_of(b, &["window"]));
            if windows.iter().any(|w| w.label == label) {
                continue;
            }
            windows.push(UsageWindow {
                label,
                period,
                used: None,
                limit: None,
                percentage: (1.0 - remaining) * 100.0,
                resets_at: ["reset_time", "resetTime"]
                    .iter()
                    .find_map(|k| b.get(*k))
                    .and_then(http::parse_time),
                reset_label: None,
                source: UsageSource::AntigravityLocal,
            });
        }
    }
    windows.retain(|w| !w.is_expired(now));
    if windows.is_empty() {
        return Some(UsageState::Unavailable(
            "agy usage reported no quota for this account.".into(),
        ));
    }
    // The most used first: it is what runs out first.
    windows.sort_by(|a, b| b.percentage.total_cmp(&a.percentage));
    windows.truncate(4);
    Some(UsageState::Available {
        windows,
        as_of: now,
        plan: None,
        notes: vec!["From agy usage".into()],
    })
}

/// The envelope may share stdout with log lines; take the first that parses.
pub fn parse_stdout(stdout: &str, now: SystemTime) -> Option<UsageState> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with('{'))
        .chain(std::iter::once(stdout.trim()))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| parse(&v, now))
}

pub struct AntigravityProvider {
    job: Option<Job<UsageState>>,
    next_due: std::time::Instant,
    last: Option<UsageState>,
}

impl Default for AntigravityProvider {
    fn default() -> Self {
        AntigravityProvider {
            job: None,
            next_due: std::time::Instant::now(),
            last: None,
        }
    }
}

impl Provider for AntigravityProvider {
    fn descriptor(&self) -> &'static Descriptor {
        &DESCRIPTOR
    }

    fn poll_usage(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState> {
        if let Some(job) = self.job.as_mut() {
            let state = job
                .poll_raw()?
                .unwrap_or_else(|| UsageState::Unavailable("Antigravity check failed.".into()));
            self.job = None;
            if self.last.as_ref() == Some(&state) {
                return None;
            }
            self.last = Some(state.clone());
            return Some(state);
        }
        let now = std::time::Instant::now();
        if now < self.next_due {
            return None;
        }
        self.next_due = now + ctx.refresh_interval.max(MIN_INTERVAL);
        let t = ctx.now;
        self.job = Some(Job::spawn(move || fetch(t)));
        None
    }

    fn request_refresh(&mut self) {
        if self.job.is_none() {
            self.next_due = std::time::Instant::now();
        }
    }

    fn is_busy(&self) -> bool {
        self.job.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_usage_envelope() {
        let out = r#"some log line
{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini models","buckets":[{"id":"gemini-5h","window":"5h","remaining_fraction":0.9,"reset_time":"2099-01-01T00:00:00Z","disabled":false},{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.5,"reset_time":"2099-01-01T00:00:00Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-5h","window":"5h","remainingFraction":0.25},{"id":"3p-x","window":"weekly","remaining_fraction":0.1,"disabled":true}]}]}}}"#;
        let Some(UsageState::Available { windows, .. }) = parse_stdout(out, SystemTime::now()) else {
            panic!("expected usage")
        };
        let got: Vec<_> = windows.iter().map(|w| (w.label, w.percentage.round())).collect();
        assert_eq!(
            got,
            vec![("Claude/GPT 5h", 75.0), ("Gemini week", 50.0), ("Gemini 5h", 10.0)]
        );
        assert!(windows[1].resets_at.is_some());
    }

    #[test]
    fn failures_and_other_output_are_not_quota() {
        let now = SystemTime::now();
        assert_eq!(parse_stdout("Error: not signed in", now), None);
        assert_eq!(
            parse_stdout(r#"{"status":"ERROR","command":{"name":"usage"}}"#, now),
            None
        );
        assert!(matches!(
            parse_stdout(
                r#"{"groups":[{"name":"Gemini","buckets":[{"remaining_fraction":1.5}]}]}"#,
                now
            ),
            Some(UsageState::Unavailable(_))
        ));
    }

    #[test]
    fn versions_and_zed_cli_names() {
        assert_eq!(version_in("agy 1.5.22 (abc)"), Some((1, 5, 22)));
        assert_eq!(version_in("v1.10.0"), Some((1, 10, 0)));
        assert_eq!(version_in("no version"), None);
        assert!((1, 10, 0) >= MIN_VERSION && (1, 5, 21) < MIN_VERSION);

        let dir = std::env::temp_dir().join(format!("tg-monitor-agy-{}", std::process::id()));
        let deep = dir.join("0.3.1").join("bin");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("cli_windows_x64.exe"), b"").unwrap();
        std::fs::write(deep.join("readme.txt"), b"").unwrap();
        assert_eq!(newest_cli_in(&dir), Some(deep.join("cli_windows_x64.exe")));
        std::fs::remove_dir_all(dir).ok();
    }
}
