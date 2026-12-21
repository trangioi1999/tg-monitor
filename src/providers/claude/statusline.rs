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
//!
//! The payload also carries `context_window`: how full this session's context is.
//! The bridge stores those numbers, the model name and the process IDs above it
//! in one small file per session ([`CONTEXT_DIR`]), so the widget can show them
//! on the right session. Reading them costs no tokens: Claude Code runs the
//! status line locally after each reply.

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
/// One file per session, named after its session ID.
pub const CONTEXT_DIR: &str = "claude-sessions";
/// Session files untouched for this long are deleted.
const CONTEXT_KEEP_SECS: i64 = 7 * 24 * 3600;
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
    #[serde(default)]
    pub session_id: Option<String>,
    /// Set with `--name`, `/rename`, or Claude Code's own title for the session.
    #[serde(default)]
    pub session_name: Option<String>,
    #[serde(default)]
    pub context_window: Option<ContextWindow>,
    #[serde(default)]
    pub effort: Option<Effort>,
    /// The session's folder: where project settings are looked up.
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub workspace: Option<Workspace>,
    #[serde(default)]
    pub cost: Option<Cost>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Workspace {
    #[serde(default)]
    pub current_dir: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Cost {
    /// How long the session has run.
    #[serde(default)]
    pub total_duration_ms: Option<u64>,
}

/// `effort` of the payload: the session's reasoning effort ("low" … "max").
#[derive(Debug, Deserialize, Default)]
pub struct Effort {
    #[serde(default)]
    pub level: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct Model {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

/// `context_window` of the payload. Every field may be null early in a session.
#[derive(Debug, Deserialize, Default)]
pub struct ContextWindow {
    #[serde(default)]
    pub total_input_tokens: Option<u64>,
    #[serde(default)]
    pub context_window_size: Option<u64>,
    #[serde(default)]
    pub used_percentage: Option<f64>,
}

/// What the bridge stores for one session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextRecord {
    pub format: u32,
    pub updated_at: i64,
    /// The session's name, when it has one.
    #[serde(default)]
    pub name: Option<String>,
    pub model: Option<String>,
    pub used_percentage: f64,
    pub used_tokens: u64,
    pub window_tokens: u64,
    /// The bridge's parent, grandparent… One of them is the Claude Code session.
    pub pids: Vec<u32>,
    /// The session ID: the record's file name, not stored in it.
    #[serde(skip)]
    pub session_id: String,
}

impl ContextRecord {
    /// `None` until the session's first reply (and right after `/compact`).
    pub fn usage(&self) -> Option<crate::core::state::ContextUsage> {
        if self.window_tokens == 0 || self.used_tokens == 0 {
            return None;
        }
        Some(crate::core::state::ContextUsage {
            model: self.model.clone(),
            used_percentage: self.used_percentage,
            used_tokens: self.used_tokens,
            window_tokens: self.window_tokens,
            updated_at: self.updated_at,
        })
    }
}

/// The record for this payload's session, when it has a session ID. Before the
/// first reply Claude Code sends nulls and zeros: the context is left empty then.
pub fn context_from_input(input: &StatusLineInput, now: i64, pids: Vec<u32>) -> Option<(String, ContextRecord)> {
    let id: String = input
        .session_id
        .as_deref()?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    if id.is_empty() {
        return None;
    }
    let cw = input.context_window.as_ref();
    let (used, window) = context_tokens(input);
    let pct = if used > 0 {
        cw.and_then(|c| c.used_percentage)
            .unwrap_or(used as f64 * 100.0 / window as f64)
            .clamp(0.0, 100.0)
    } else {
        0.0
    };
    let name = input
        .session_name
        .as_deref()
        .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(80).collect());
    Some((
        id,
        ContextRecord {
            format: 1,
            updated_at: now,
            name,
            model: input.model.as_ref().and_then(|m| m.display_name.clone()),
            used_percentage: pct,
            used_tokens: used,
            window_tokens: window,
            pids,
            session_id: String::new(),
        },
    ))
}

/// Tokens in this session's context and the window's size. Used is 0 until the
/// window size is known. The widget's context ring reads the same figures.
fn context_tokens(input: &StatusLineInput) -> (u64, u64) {
    let cw = input.context_window.as_ref();
    let window = cw.and_then(|c| c.context_window_size).unwrap_or(0);
    let used = if window > 0 {
        cw.and_then(|c| c.total_input_tokens).unwrap_or(0)
    } else {
        0
    };
    (used, window)
}

/// How far this session is towards auto-compact. Claude Code's `used_percentage`
/// is measured against the auto-compact window from version 2.1.336 (before that,
/// against the whole window), so older versions show nothing rather than a wrong figure.
fn auto_compact_percentage(input: &StatusLineInput) -> Option<f64> {
    const SINCE: [u32; 3] = [2, 1, 336];
    let version: Vec<u32> = input
        .version
        .as_deref()?
        .split('.')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    if version.as_slice() < SINCE.as_slice() {
        return None;
    }
    let p = input.context_window.as_ref()?.used_percentage?;
    p.is_finite().then(|| p.clamp(0.0, 100.0))
}

/// Smallest auto-compact window Claude Code accepts.
const MIN_COMPACT_WINDOW: u64 = 100_000;

/// A window size as written in settings or the environment: a token count, or a
/// number with `k` / `M`. In a settings value a bare 100–1000 means thousands, as
/// with `/autocompact`. `auto` (the default window) and anything else read as none.
fn parse_window(text: &str, bare_thousands: bool) -> Option<u64> {
    let t = text.trim().to_ascii_lowercase();
    let (num, mult) = match t.strip_suffix('k') {
        Some(n) => (n, 1_000.0),
        None => match t.strip_suffix('m') {
            Some(n) => (n, 1_000_000.0),
            None => (t.as_str(), 1.0),
        },
    };
    let n: f64 = num.trim().parse().ok().filter(|n: &f64| n.is_finite() && *n > 0.0)?;
    let mult = if mult == 1.0 && bare_thousands && (100.0..=1000.0).contains(&n) {
        1_000.0
    } else {
        mult
    };
    Some((n * mult) as u64)
}

fn window_value(v: &serde_json::Value) -> Option<u64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64().filter(|n| *n > 0.0).map(|n| n as u64),
        serde_json::Value::String(s) => parse_window(s, true),
        _ => None,
    }
}

/// The auto-compact window one settings file sets for `model_id`: the model's own
/// entry in `modelSettings` (what `/autocompact` saves), else `autoCompactWindow`.
pub fn compact_window_in(settings: &serde_json::Value, model_id: Option<&str>) -> Option<u64> {
    let per_model = model_id.and_then(|id| {
        let models = settings.get("modelSettings")?;
        // "claude-opus-5-5[1m]" is saved under "claude-opus-5-5".
        let base = id.split('[').next().unwrap_or(id);
        [id, base]
            .iter()
            .find_map(|k| models.get(*k)?.get("autoCompactWindow").and_then(window_value))
    });
    per_model.or_else(|| settings.get("autoCompactWindow").and_then(window_value))
}

/// The auto-compact window set on this machine, if any: `CLAUDE_CODE_AUTO_COMPACT_WINDOW`,
/// else the most specific settings file that sets one (the project's local
/// settings, the project's, then the user's). A window set only with
/// `claude --autocompact` cannot be seen from here.
fn configured_compact_window(input: &StatusLineInput) -> Option<u64> {
    if let Some(w) = std::env::var("CLAUDE_CODE_AUTO_COMPACT_WINDOW")
        .ok()
        .and_then(|v| parse_window(&v, false))
    {
        return Some(w);
    }
    let model_id = input.model.as_ref().and_then(|m| m.id.as_deref());
    let mut files = Vec::new();
    if let Some(cwd) = input.cwd.as_deref().filter(|c| !c.is_empty()) {
        let dir = Path::new(cwd).join(".claude");
        files.push(dir.join("settings.local.json"));
        files.push(dir.join("settings.json"));
    }
    files.extend(super::connect::settings_path());
    files.iter().find_map(|f| {
        let bytes = std::fs::read(f).ok()?;
        // Windows editors may add a byte order mark.
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        compact_window_in(&json, model_id)
    })
}

/// The process IDs above this one, nearest first.
fn ancestor_pids() -> Vec<u32> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let (Ok(mut sys), Ok(me)) = (System::new(), sysinfo::get_current_pid()) else {
        return Vec::new();
    };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut out = Vec::new();
    let mut cur = me;
    while out.len() < 8 {
        let Some(parent) = sys.process(cur).and_then(|p| p.parent()) else {
            break;
        };
        if parent.as_u32() == 0 || out.contains(&parent.as_u32()) {
            break;
        }
        out.push(parent.as_u32());
        cur = parent;
    }
    out
}

/// Every session's context record in `data_dir`, deleting those too old to matter.
pub fn load_contexts(data_dir: &Path, now: i64) -> Vec<ContextRecord> {
    let Ok(entries) = std::fs::read_dir(data_dir.join(CONTEXT_DIR)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let rec = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<ContextRecord>(&b).ok());
        match rec {
            Some(mut r) if now - r.updated_at < CONTEXT_KEEP_SECS => {
                r.session_id = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.push(r)
            }
            _ => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    out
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

/// The default status line text (when no `--chain` command is given), plain.
pub fn default_status_text(input: &StatusLineInput) -> String {
    status_text(input, &Extras::default(), false)
}

/// What the status line shows that is not in Claude Code's payload.
#[derive(Debug, Default)]
pub struct Extras {
    /// The auto-compact window set on the machine ([`configured_compact_window`]).
    pub compact_window: Option<u64>,
    /// The git branch of the session's folder ([`git_branch`]).
    pub branch: Option<String>,
}

const BAR_CELLS: usize = 10;

/// Wraps `text` in an ANSI style when `color` is on.
fn paint(color: bool, style: &str, text: &str) -> String {
    if color {
        format!("\x1b[{style}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

/// Green, then amber from 60%, red from 85%: the widget's thresholds.
fn level_style(pct: f64) -> &'static str {
    if pct >= 85.0 {
        "31"
    } else if pct >= 60.0 {
        "33"
    } else {
        "32"
    }
}

fn format_duration(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}h {}m", s / 3600, s % 3600 / 60)
    } else {
        format!("{}m {}s", s / 60, s % 60)
    }
}

/// The status line, on two lines:
///
/// ```text
/// [Opus 5.5 - high] 📁 my-app | 🌿 feature/auth
/// ██░░░░░░░░ 15% · 59.3K/400K | 5h 13% · 7d 54% | ⏱ 12m 3s
/// ```
///
/// The context is shown against the auto-compact window set on the machine, else
/// against the model's whole window. `color` adds ANSI colours, which Claude Code shows.
pub fn status_text(input: &StatusLineInput, extras: &Extras, color: bool) -> String {
    use crate::ui::view::format_tokens;
    let sep = paint(color, "90", " | ");
    let dot = paint(color, "90", " · ");

    let mut head = Vec::new();
    let effort = input
        .effort
        .as_ref()
        .and_then(|e| e.level.as_deref())
        .map(str::trim)
        .filter(|l| !l.is_empty());
    let model = match (input.model.as_ref().and_then(|m| m.display_name.clone()), effort) {
        (Some(name), Some(level)) => Some(format!("{name} - {level}")),
        (Some(name), None) => Some(name),
        (None, Some(level)) => Some(level.to_owned()),
        (None, None) => None,
    };
    let folder = input
        .workspace
        .as_ref()
        .and_then(|w| w.current_dir.as_deref())
        .or(input.cwd.as_deref())
        .and_then(|d| Path::new(d).file_name())
        .map(|n| n.to_string_lossy().into_owned());
    let mut place = Vec::new();
    if let Some(f) = folder {
        place.push(format!("📁 {f}"));
    }
    if let Some(b) = &extras.branch {
        place.push(format!("🌿 {b}"));
    }
    if let Some(m) = model {
        head.push(paint(color, "36", &format!("[{m}]")));
    }
    if !place.is_empty() {
        head.push(place.join(&sep));
    }

    let mut body = Vec::new();
    // This session's context, once Claude has replied.
    let (used, window) = context_tokens(input);
    if used > 0 {
        // Never above the model's own window, never below Claude Code's minimum.
        let configured = extras.compact_window.map(|w| w.max(MIN_COMPACT_WINDOW).min(window));
        let of = configured.unwrap_or(window);
        let p = (used as f64 * 100.0 / of as f64).clamp(0.0, 100.0);
        let filled = ((p / 100.0 * BAR_CELLS as f64).round() as usize).min(BAR_CELLS);
        let bar = if color {
            format!(
                "{}{}",
                paint(color, level_style(p), &"█".repeat(filled)),
                paint(color, "38;5;238", &"█".repeat(BAR_CELLS - filled))
            )
        } else {
            format!("{}{}", "█".repeat(filled), "░".repeat(BAR_CELLS - filled))
        };
        let mut ctx = format!(
            "{bar} {}{dot}{}/{}",
            paint(color, level_style(p), &format!("{p:.0}%")),
            format_tokens(used),
            format_tokens(of)
        );
        // No window set here, but Claude Code says how far auto-compact is.
        if configured.is_none()
            && let Some(ac) = auto_compact_percentage(input)
        {
            ctx.push_str(&format!(
                "{dot}auto-compact {}",
                paint(color, level_style(ac), &format!("{ac:.0}%"))
            ));
        }
        body.push(ctx);
    }
    if let Some(l) = &input.rate_limits {
        let limits: Vec<String> = [("5h", &l.five_hour), ("7d", &l.seven_day)]
            .into_iter()
            .filter_map(|(name, w)| {
                let w = w.as_ref()?;
                Some(format!(
                    "{name} {}",
                    paint(
                        color,
                        level_style(w.used_percentage),
                        &format!("{:.0}%", w.used_percentage)
                    )
                ))
            })
            .collect();
        if !limits.is_empty() {
            body.push(limits.join(&dot));
        }
    }
    if let Some(ms) = input
        .cost
        .as_ref()
        .and_then(|c| c.total_duration_ms)
        .filter(|ms| *ms > 0)
    {
        body.push(paint(color, "90", &format!("⏱ {}", format_duration(ms))));
    }

    [head.join(" "), body.join(&sep)]
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The branch checked out in `dir` or the repository above it, read from `.git/HEAD`
/// (no git process). A detached HEAD shows its short commit.
pub fn git_branch(dir: &Path) -> Option<String> {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        let dotgit = d.join(".git");
        let git_dir = if dotgit.is_dir() {
            Some(dotgit)
        } else if dotgit.is_file() {
            // A worktree or submodule: "gitdir: <path>".
            let text = std::fs::read_to_string(&dotgit).ok()?;
            let target = text.trim().strip_prefix("gitdir:")?.trim();
            Some(d.join(target))
        } else {
            None
        };
        if let Some(g) = git_dir {
            let head = std::fs::read_to_string(g.join("HEAD")).ok()?;
            let head = head.trim();
            return match head.strip_prefix("ref:") {
                Some(r) => Some(r.trim().trim_start_matches("refs/heads/").to_owned()),
                None => Some(head.chars().take(7).collect()).filter(|h: &String| !h.is_empty()),
            };
        }
        cur = d.parent();
    }
    None
}

fn extras(input: &StatusLineInput) -> Extras {
    let dir = input
        .workspace
        .as_ref()
        .and_then(|w| w.current_dir.as_deref())
        .or(input.cwd.as_deref())
        .filter(|d| !d.is_empty());
    Extras {
        compact_window: configured_compact_window(input),
        branch: dir.and_then(|d| git_branch(Path::new(d))),
    }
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
    if let Some((id, record)) = context_from_input(&input, now_secs(), ancestor_pids())
        && let Ok(json) = serde_json::to_vec(&record)
    {
        let dir = data_dir.join(CONTEXT_DIR);
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::storage::settings::write_atomic(&dir.join(format!("{id}.json")), &json);
    }

    let chain = args
        .iter()
        .position(|a| a == "--chain")
        .map(|i| args[i + 1..].join(" "))
        // Set up by Connect: the user's previous status line command, saved to a file.
        .or_else(|| std::fs::read_to_string(data_dir.join(super::connect::CHAIN_FILE)).ok())
        .filter(|c| !c.trim().is_empty())
        // Run from a chained command: never chain again.
        .filter(|_| std::env::var_os(IN_BRIDGE_ENV).is_none())
        // A chain to a bridge of this app would start bridges without end.
        .filter(|c| {
            let loops = super::connect::is_bridge_command(c);
            if loops {
                super::connect::drop_bridge_chain(data_dir);
            }
            !loops
        });
    let mut stdout = std::io::stdout().lock();
    match chain {
        Some(command) => match run_chained(&command, &raw) {
            Some(out) => {
                let _ = stdout.write_all(&out);
            }
            None => {
                let _ = writeln!(stdout, "{}", status_text(&input, &extras(&input), true));
            }
        },
        None => {
            let _ = writeln!(stdout, "{}", status_text(&input, &extras(&input), true));
        }
    }
    0
}

/// Set for the chained command: a bridge started under it does not chain again.
const IN_BRIDGE_ENV: &str = "TG_MONITOR_IN_BRIDGE";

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
    cmd.env(IN_BRIDGE_ENV, "1");
    // The bridge has no console (GUI subsystem): a console program it starts would
    // open a window of its own each time.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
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
        assert_eq!(default_status_text(&input).lines().last(), Some("5h 24% · 7d 41%"));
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
        assert_eq!(default_status_text(&input), "[Sonnet]");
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
    fn auto_compact_shown_from_the_version_that_measures_it() {
        let text = |version: &str| {
            let input: StatusLineInput = serde_json::from_str(&format!(
                r#"{{"version":"{version}","model":{{"display_name":"Opus"}},
                    "context_window":{{"total_input_tokens":120000,"context_window_size":200000,"used_percentage":72.4}},
                    "rate_limits":{{"five_hour":{{"used_percentage":5,"resets_at":1}}}}}}"#
            ))
            .unwrap();
            default_status_text(&input)
        };
        assert_eq!(
            text("2.1.336"),
            "[Opus]\n██████░░░░ 60% · 120K/200K · auto-compact 72% | 5h 5%"
        );
        assert_eq!(
            text("2.2.0"),
            "[Opus]\n██████░░░░ 60% · 120K/200K · auto-compact 72% | 5h 5%"
        );
        // Older versions measure against the whole window: not shown as auto-compact.
        assert_eq!(text("2.1.90"), "[Opus]\n██████░░░░ 60% · 120K/200K | 5h 5%");
        assert_eq!(text("dev"), "[Opus]\n██████░░░░ 60% · 120K/200K | 5h 5%");
    }

    #[test]
    fn compact_window_from_settings() {
        let v = |j: &str| serde_json::from_str::<serde_json::Value>(j).unwrap();
        let top = v(r#"{"autoCompactWindow":400000}"#);
        assert_eq!(compact_window_in(&top, Some("claude-opus-5-5")), Some(400_000));
        // The model's own entry wins; "[1m]" is saved under the plain ID.
        let both =
            v(r#"{"autoCompactWindow":400000,"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":"500k"}}}"#);
        assert_eq!(compact_window_in(&both, Some("claude-opus-5-5[1m]")), Some(500_000));
        assert_eq!(compact_window_in(&both, Some("claude-sonnet-5-5")), Some(400_000));
        // "auto" is no window of its own.
        let auto =
            v(r#"{"autoCompactWindow":400000,"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":"auto"}}}"#);
        assert_eq!(compact_window_in(&auto, Some("claude-opus-5-5")), Some(400_000));
        assert_eq!(compact_window_in(&v("{}"), None), None);
        assert_eq!(parse_window("400", true), Some(400_000));
        assert_eq!(parse_window("1M", false), Some(1_000_000));
        assert_eq!(parse_window("400000", false), Some(400_000));
        assert_eq!(parse_window("auto", true), None);
    }

    #[test]
    fn context_shown_against_the_compact_window() {
        let input: StatusLineInput = serde_json::from_str(
            r#"{"version":"2.1.400","model":{"id":"claude-opus-5-5","display_name":"Opus 5.5"},"effort":{"level":"high"},
                "cwd":"/home/me/my-app","cost":{"total_duration_ms":723000},
                "context_window":{"total_input_tokens":59300,"context_window_size":1000000,"used_percentage":15},
                "rate_limits":{"five_hour":{"used_percentage":13,"resets_at":1},"seven_day":{"used_percentage":54,"resets_at":1}}}"#,
        )
        .unwrap();
        let text = |w| {
            let extras = Extras {
                compact_window: w,
                branch: Some("feature/auth".into()),
            };
            status_text(&input, &extras, false)
        };
        assert_eq!(
            text(Some(400_000)),
            "[Opus 5.5 - high] 📁 my-app | 🌿 feature/auth\n\
             █░░░░░░░░░ 15% · 59.3K/400K | 5h 13% · 7d 54% | ⏱ 12m 3s"
        );
        // Capped at the model's window, raised to Claude Code's minimum.
        assert!(text(Some(2_000_000)).contains(" 6% · 59.3K/1M | "));
        assert!(text(Some(50_000)).contains("██████░░░░ 59% · 59.3K/100K | "));
        // Nothing set here: the model's window, and Claude Code's own auto-compact figure.
        assert!(text(None).contains(" 6% · 59.3K/1M · auto-compact 15% | "));
        // Colours wrap the parts; the text is the same.
        let extras = Extras::default();
        let colored = status_text(&input, &extras, true);
        assert!(colored.contains("\x1b[36m[Opus 5.5 - high]\x1b[0m"));
        assert!(colored.contains("\x1b[32m15%\x1b[0m") || colored.contains("\x1b[32m6%\x1b[0m"));
    }

    #[test]
    fn branch_from_git_head() {
        let dir = std::env::temp_dir().join(format!("tgm-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("src/ui")).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/feature/auth\n").unwrap();
        assert_eq!(git_branch(&dir.join("src/ui")).as_deref(), Some("feature/auth"));
        std::fs::write(dir.join(".git/HEAD"), "96d09ef0123456789\n").unwrap();
        assert_eq!(git_branch(&dir).as_deref(), Some("96d09ef"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn effort_follows_the_model() {
        let input: StatusLineInput =
            serde_json::from_str(r#"{"model":{"display_name":"Opus 5.5"},"effort":{"level":"high"}}"#).unwrap();
        assert_eq!(default_status_text(&input), "[Opus 5.5 - high]");
        let input: StatusLineInput =
            serde_json::from_str(r#"{"model":{"display_name":"Opus 5.5"},"effort":{"level":null}}"#).unwrap();
        assert_eq!(default_status_text(&input), "[Opus 5.5]");
    }

    #[test]
    fn context_record_per_session() {
        let input: StatusLineInput = serde_json::from_str(
            r#"{"session_id":"ab/../c1","model":{"display_name":"Opus"},
                "transcript_path":"/secret/t.jsonl",
                "context_window":{"total_input_tokens":322500,"total_output_tokens":900,
                  "context_window_size":400000,"used_percentage":81,"remaining_percentage":19,
                  "current_usage":{"input_tokens":1,"output_tokens":2,"cache_creation_input_tokens":3,"cache_read_input_tokens":4}}}"#,
        )
        .unwrap();
        let (id, rec) = context_from_input(&input, 7, vec![10, 20]).unwrap();
        assert_eq!(id, "abc1");
        assert_eq!(rec.used_percentage, 81.0);
        assert_eq!((rec.used_tokens, rec.window_tokens), (322_500, 400_000));
        assert_eq!(rec.model.as_deref(), Some("Opus"));
        assert!(!serde_json::to_string(&rec).unwrap().contains("secret"));
        assert_eq!(rec.name, None);
        assert!(rec.usage().is_some());

        // Null percentage early on: computed from the tokens.
        let input: StatusLineInput = serde_json::from_str(
            r#"{"session_id":"s","context_window":{"total_input_tokens":50000,"context_window_size":200000,"used_percentage":null}}"#,
        )
        .unwrap();
        assert_eq!(context_from_input(&input, 0, vec![]).unwrap().1.used_percentage, 25.0);
        assert_eq!(default_status_text(&input), "███░░░░░░░ 25% · 50K/200K");
        // Before the first reply: zeros. The name is kept, the context is empty.
        let input: StatusLineInput = serde_json::from_str(
            r#"{"session_id":"s","session_name":"  Fix   the\nlogin bug ","context_window":{"total_input_tokens":0,"context_window_size":200000,"current_usage":null}}"#,
        )
        .unwrap();
        let (_, rec) = context_from_input(&input, 0, vec![]).unwrap();
        assert_eq!(rec.name.as_deref(), Some("Fix the login bug"));
        assert!(rec.usage().is_none());
        let input: StatusLineInput = serde_json::from_str(r#"{"model":{"display_name":"Opus"}}"#).unwrap();
        assert!(context_from_input(&input, 0, vec![]).is_none(), "no session ID");
    }

    #[test]
    fn loads_and_prunes_context_files() {
        let dir = std::env::temp_dir().join(format!("tgm-ctx-{}", std::process::id()));
        let sub = dir.join(CONTEXT_DIR);
        std::fs::create_dir_all(&sub).unwrap();
        let rec = |at| ContextRecord {
            format: 1,
            updated_at: at,
            name: None,
            model: None,
            used_percentage: 10.0,
            used_tokens: 1,
            window_tokens: 10,
            pids: vec![1],
            session_id: String::new(),
        };
        std::fs::write(sub.join("new.json"), serde_json::to_vec(&rec(1_000_000)).unwrap()).unwrap();
        std::fs::write(sub.join("old.json"), serde_json::to_vec(&rec(0)).unwrap()).unwrap();
        std::fs::write(sub.join("bad.json"), b"{").unwrap();
        let got = load_contexts(&dir, 1_000_100);
        // The session ID comes from the file name.
        let want = ContextRecord {
            session_id: "new".into(),
            ..rec(1_000_000)
        };
        assert_eq!(got, vec![want]);
        assert!(!sub.join("old.json").exists() && !sub.join("bad.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn this_process_has_ancestors() {
        assert!(!ancestor_pids().is_empty());
    }

    #[test]
    fn snippet_quotes_paths_with_spaces() {
        let s = settings_snippet(Path::new("/Applications/TG Monitor.app/Contents/MacOS/tg-monitor"));
        assert!(s.contains(r#"\"/Applications/TG Monitor.app/Contents/MacOS/tg-monitor\" statusline"#));
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["statusLine"]["type"], "command");
    }
}
