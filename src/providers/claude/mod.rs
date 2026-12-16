//! Claude Code provider: CLI session detection plus account usage from the statusLine bridge.

pub mod connect;
pub mod statusline;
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
}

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

    /// Reading the bridge file costs one `stat` per tick. It is parsed only when it changes.
    fn poll_usage(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState> {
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

    fn request_refresh(&mut self) {
        self.force = true;
    }

    fn setup(&self) -> Option<SetupAction> {
        let has_data = matches!(self.last, Some(UsageState::Available { .. }));
        (!self.connected && !has_data && self.settings_file.is_some()).then_some(SetupAction::ConnectClaude)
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
