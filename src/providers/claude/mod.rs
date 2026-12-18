//! Claude Code provider: CLI session detection plus account usage from the statusLine bridge.

pub mod account;
pub mod connect;
pub mod statusline;
pub mod transcript;
pub mod usage;

use std::time::SystemTime;

use super::{Descriptor, InstallHints, Provider, UsageContext};
use crate::core::state::{ProviderId, SetupAction, UsageState};
use crate::monitor::process::MatchRules;

pub static DESCRIPTOR: Descriptor = Descriptor {
    id: ProviderId::Claude,
    display_name: "Claude",
    rules: MatchRules {
        // `claude` / `claude.exe` (npm shim or native installer launcher).
        names: &["claude"],
        // Native installer: ~/.local/share/claude/versions/<version> (binary named by version).
        exe_contains: &["/claude/versions/", "/@anthropic-ai/claude-code/"],
        // npm install run through Node: node .../@anthropic-ai/claude-code/cli.js
        script_contains: &["@anthropic-ai/claude-code"],
        // The Claude desktop app shares the name `Claude`/`claude.exe` and is not a CLI session.
        exclude_exe_contains: &["claude.app/contents/macos/claude", "/anthropicclaude/"],
    },
    install: InstallHints {
        commands: &["claude"],
        apps: &[],
        // Claude Code writes ~/.claude.json on first run.
        home_markers: &[".claude.json"],
    },
};

pub struct ClaudeProvider {
    /// Modification time of the bridge file when it was last read.
    seen_mtime: Option<SystemTime>,
    /// Modification time of the bridge's heartbeat file when last read.
    beat_mtime: Option<SystemTime>,
    last: Option<UsageState>,
    force: bool,
    /// Expiry of the soonest usage window, so the state is recomputed when it passes.
    next_expiry: Option<SystemTime>,
    /// Claude Code's settings file, its modification time when last read, and whether
    /// its status line runs the bridge.
    settings_file: Option<std::path::PathBuf>,
    settings_mtime: Option<SystemTime>,
    connected: bool,
    /// Account usage (see `account`): the request in flight, when the next one is
    /// due, and its latest result.
    account_job: Option<crate::providers::http::HttpJob>,
    account_due: std::time::Instant,
    account: Option<UsageState>,
    account_enabled: bool,
    /// What was last reported, so only changes are sent.
    reported: Option<UsageState>,
}

/// Fewest seconds between two account usage requests, whatever the settings say.
const ACCOUNT_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);
/// After the network blocked the request, wait this long.
const ACCOUNT_BLOCKED_RETRY: std::time::Duration = std::time::Duration::from_secs(1800);
/// After "too many requests", wait this long.
const ACCOUNT_BACKOFF: std::time::Duration = std::time::Duration::from_secs(600);

impl ClaudeProvider {
    pub fn new() -> ClaudeProvider {
        ClaudeProvider {
            seen_mtime: None,
            beat_mtime: None,
            last: None,
            force: true,
            next_expiry: None,
            settings_file: connect::settings_path(),
            settings_mtime: None,
            connected: false,
            account_job: None,
            account_due: std::time::Instant::now(),
            account: None,
            account_enabled: true,
            reported: None,
        }
    }

    /// Polls the account usage request. Returns true when its result changed.
    fn poll_account(&mut self, ctx: &UsageContext<'_>) -> bool {
        if !self.account_enabled {
            return false;
        }
        let now = std::time::Instant::now();
        if let Some(job) = self.account_job.as_mut() {
            let Some(resp) = job.poll() else { return false };
            self.account_job = None;
            let limited = matches!(resp, Ok((429, _)));
            let state = account::finish(resp, ctx.now);
            if state == UsageState::Unavailable(account::BLOCKED.into()) {
                // A blocked network stays blocked; ask again rarely (Refresh still asks now).
                self.account_due = now + ACCOUNT_BLOCKED_RETRY;
            } else if limited {
                self.account_due = now + ACCOUNT_BACKOFF;
            }
            let changed = self.account.as_ref() != Some(&state);
            self.account = Some(state);
            return changed;
        }
        if now < self.account_due {
            return false;
        }
        self.account_due = now + ctx.refresh_interval.max(ACCOUNT_MIN_INTERVAL);
        let version = std::fs::read(ctx.data_dir.join(statusline::SEEN_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<statusline::SeenRecord>(&b).ok())
            .and_then(|r| r.version);
        match account::start(ctx.now, version.as_deref()) {
            Ok(job) => {
                self.account_job = Some(job);
                false
            }
            Err(state) => {
                let changed = self.account.as_ref() != Some(&state);
                self.account = Some(state);
                changed
            }
        }
    }

    /// Account usage when there is some; otherwise the status line bridge's.
    fn combined(&self) -> Option<UsageState> {
        let bridge = self.last.clone();
        match (&self.account, &bridge) {
            (Some(a @ UsageState::Available { .. }), _) => Some(a.clone()),
            (
                account,
                Some(UsageState::Available {
                    windows,
                    as_of,
                    plan,
                    notes,
                }),
            ) => {
                // The status line's numbers only change while Claude Code runs, so
                // say why the account's own numbers are not shown.
                let why = match account {
                    Some(UsageState::Unavailable(r)) => r.as_str(),
                    _ if self.account_enabled => "Checking your Claude account…",
                    _ => "",
                };
                let mut notes = notes.clone();
                if !why.is_empty() {
                    notes.insert(
                        0,
                        format!(
                            "{}Account usage: {why} Showing Claude Code's last status line.",
                            crate::core::state::SHOWN_NOTE
                        ),
                    );
                }
                Some(UsageState::Available {
                    windows: windows.clone(),
                    as_of: *as_of,
                    plan: plan.clone(),
                    notes,
                })
            }
            // Signed in but the request failed: that is the more useful reason.
            (Some(UsageState::Unavailable(r)), _) if r != account::NO_SIGN_IN => self.account.clone(),
            _ => bridge.or_else(|| self.account.clone()),
        }
    }
}

impl Default for ClaudeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for ClaudeProvider {
    fn descriptor(&self) -> &'static Descriptor {
        &DESCRIPTOR
    }

    fn poll_usage(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState> {
        let account_changed = self.poll_account(ctx);
        let bridge_changed = self.poll_bridge(ctx).is_some();
        if !account_changed && !bridge_changed && self.reported.is_some() {
            return None;
        }
        let state = self.combined()?;
        if self.reported.as_ref() == Some(&state) {
            return None;
        }
        self.reported = Some(state.clone());
        Some(state)
    }

    fn request_refresh(&mut self) {
        self.force = true;
        if self.account_job.is_none() {
            self.account_due = std::time::Instant::now();
        }
    }

    fn is_busy(&self) -> bool {
        self.account_job.is_some()
    }

    fn setup(&self) -> Option<SetupAction> {
        let has_data = matches!(self.reported, Some(UsageState::Available { .. }));
        (!self.connected && !has_data && self.settings_file.is_some()).then_some(SetupAction::ConnectClaude)
    }
}

impl ClaudeProvider {
    /// The status line bridge (Claude Code's documented `rate_limits`).
    /// Reading its file costs one `stat` per tick; it is parsed only when it changes.
    fn poll_bridge(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState> {
        let path = super::claude_usage_file(ctx.data_dir);
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let beat_path = ctx.data_dir.join(statusline::SEEN_FILE);
        let beat_mtime = std::fs::metadata(&beat_path).and_then(|m| m.modified()).ok();
        let settings_mtime = self
            .settings_file
            .as_ref()
            .and_then(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
        let settings_changed = settings_mtime != self.settings_mtime;
        let expired = self.next_expiry.is_some_and(|t| t <= ctx.now);
        if !self.force
            && !expired
            && !settings_changed
            && mtime == self.seen_mtime
            && beat_mtime == self.beat_mtime
            && self.last.is_some()
        {
            return None;
        }
        if settings_changed || self.force {
            self.settings_mtime = settings_mtime;
            // Connected means: Claude Code runs this executable's bridge. A bridge left
            // by a copy that moved (or by the older AI Monitor build) needs Connect again.
            let exe = std::env::current_exe().ok();
            self.connected = match (self.settings_file.as_deref(), exe.as_deref()) {
                (Some(f), Some(exe)) => connect::is_connected_to(f, exe),
                _ => false,
            };
        }
        self.force = false;
        self.seen_mtime = mtime;
        self.beat_mtime = beat_mtime;
        let mut state = usage::read(&path, ctx.now);
        if self.connected && state == UsageState::Unavailable(usage::NOT_CONNECTED.into()) {
            let beat = std::fs::read(&beat_path)
                .ok()
                .and_then(|b| serde_json::from_slice::<statusline::SeenRecord>(&b).ok());
            state = UsageState::Unavailable(usage::waiting_reason(beat.as_ref()).into());
        }
        self.next_expiry = state.windows().iter().filter_map(|w| w.resets_at).min();
        if self.last.as_ref() == Some(&state) {
            return None;
        }
        self.last = Some(state.clone());
        Some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::process::ProcessInfo;

    #[test]
    fn picks_up_bridge_file_changes() {
        let dir = std::env::temp_dir().join(format!("tg-monitor-claude-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = ClaudeProvider::new();
        p.account_enabled = false;
        p.settings_file = Some(dir.join("settings.json"));
        let ctx = UsageContext {
            now: SystemTime::now(),
            data_dir: &dir,
            refresh_interval: std::time::Duration::from_secs(300),
            cli_path: None,
            running: false,
        };
        assert!(matches!(p.poll_usage(&ctx), Some(UsageState::Unavailable(_))));
        assert_eq!(p.poll_usage(&ctx), None, "unchanged state is not re-reported");

        let rec = statusline::BridgeRecord {
            format: 1,
            updated_at: statusline::now_secs(),
            claude_version: None,
            rate_limits: statusline::RateLimits {
                five_hour: Some(statusline::RateWindow {
                    used_percentage: 12.0,
                    resets_at: Some(statusline::now_secs() + 3600),
                }),
                ..Default::default()
            },
        };
        crate::storage::settings::write_atomic(
            &super::super::claude_usage_file(&dir),
            &serde_json::to_vec(&rec).unwrap(),
        )
        .unwrap();
        p.request_refresh();
        let state = p.poll_usage(&ctx).expect("new state");
        assert_eq!(state.primary().unwrap().percentage, 12.0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn bridge_fallback_says_why_the_account_failed() {
        let mut p = ClaudeProvider::new();
        p.last = Some(UsageState::Available {
            windows: vec![],
            as_of: SystemTime::now(),
            plan: None,
            notes: vec!["Claude Code 2.1".into()],
        });
        p.account = Some(UsageState::Unavailable(account::EXPIRED.into()));
        let state = p.combined().unwrap();
        assert!(state.shown_note().unwrap().contains(account::EXPIRED));
        p.account = Some(UsageState::Available {
            windows: vec![],
            as_of: SystemTime::now(),
            plan: None,
            notes: vec![],
        });
        assert_eq!(p.combined().unwrap().shown_note(), None);
    }

    #[test]
    fn detection_rules() {
        let info = |name: &str, exe: &str| ProcessInfo {
            pid: 1,
            name: name.into(),
            exe: Some(exe.into()),
            ..Default::default()
        };
        let r = &DESCRIPTOR.rules;
        assert!(r.matches(&info("claude", "c:/users/a/.local/bin/claude.exe"), &[]));
        assert!(r.matches(&info("2.1.90", "/users/a/.local/share/claude/versions/2.1.90"), &[]));
        assert!(!r.matches(&info("claude", "/applications/claude.app/contents/macos/claude"), &[]));
        assert!(!r.matches(
            &info("claude", "c:/users/a/appdata/local/anthropicclaude/app-0.9/claude.exe"),
            &[]
        ));
    }
}
