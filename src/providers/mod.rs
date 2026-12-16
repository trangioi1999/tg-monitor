//! Provider adapters. Each provider owns its detection rules and its usage source.
//! They are independent of OS-specific process code: they only see `ProcessInfo`.
//!
//! To add a provider: create a module with a `Descriptor` and a `Provider` impl,
//! add an id to `ProviderId`, and register it in `registry()`.

pub mod claude;
pub mod cli;
pub mod codex;
pub mod gemini;
pub mod kiro;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::core::state::{ProviderId, UsageState};
use crate::monitor::process::MatchRules;

pub struct Descriptor {
    pub id: ProviderId,
    pub display_name: &'static str,
    pub rules: MatchRules,
}

/// Inputs a provider needs to refresh its usage. It is built by the scheduler each tick.
pub struct UsageContext<'a> {
    pub now: SystemTime,
    pub data_dir: &'a std::path::Path,
    /// Base refresh interval for sources that cost something to query (CLI calls).
    pub refresh_interval: Duration,
    /// User-configured CLI path for this provider, if any.
    pub cli_path: Option<&'a str>,
    /// Whether the provider has a running session right now.
    pub running: bool,
}

pub trait Provider: Send {
    fn descriptor(&self) -> &'static Descriptor;

    /// Non-blocking. It returns `Some` when the usage state changed. A slow source
    /// (a CLI call) starts work here and reports it on a later call.
    fn poll_usage(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState>;

    /// Ask for a refresh on the next poll, ignoring the interval.
    fn request_refresh(&mut self) {}

    /// True while background work runs. The worker then polls more often so the
    /// result shows promptly.
    fn is_busy(&self) -> bool {
        false
    }

    /// Stop any background work (e.g. kill a running CLI query).
    fn shutdown(&mut self) {}
}

pub fn registry() -> Vec<Box<dyn Provider>> {
    vec![
        Box::new(claude::ClaudeProvider::new()),
        Box::new(kiro::KiroProvider::new()),
        Box::new(codex::CodexProvider::default()),
        Box::new(gemini::GeminiProvider::default()),
    ]
}

/// Where Claude Code's statusline bridge stores its latest payload.
pub fn claude_usage_file(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join(claude::statusline::USAGE_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_every_provider_once() {
        let ids: Vec<ProviderId> = registry().iter().map(|p| p.descriptor().id).collect();
        assert_eq!(ids, ProviderId::ALL.to_vec());
    }
}
