//! Claude Code provider: CLI session detection plus account usage from the statusLine bridge.

pub mod statusline;
pub mod usage;

use std::time::SystemTime;

use super::{Descriptor, Provider, UsageContext};
use crate::core::state::{ProviderId, UsageState};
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
};

pub struct ClaudeProvider {
    /// Modification time of the bridge file when it was last read.
    seen_mtime: Option<SystemTime>,
    last: Option<UsageState>,
    force: bool,
    /// Expiry of the soonest usage window, so the state is recomputed when it passes.
    next_expiry: Option<SystemTime>,
}

impl ClaudeProvider {
    pub fn new() -> ClaudeProvider {
        ClaudeProvider {
            seen_mtime: None,
            last: None,
            force: true,
            next_expiry: None,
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
        let expired = self.next_expiry.is_some_and(|t| t <= ctx.now);
        if !self.force && !expired && mtime == self.seen_mtime && self.last.is_some() {
            return None;
        }
        self.force = false;
        self.seen_mtime = mtime;
        let state = usage::read(&path, ctx.now);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::process::ProcessInfo;

    #[test]
    fn picks_up_bridge_file_changes() {
        let dir = std::env::temp_dir().join(format!("ai-monitor-claude-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = ClaudeProvider::new();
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
