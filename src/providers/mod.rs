//! Provider adapters. Each provider owns its detection rules and its usage source.
//! They are independent of OS-specific process code: they only see `ProcessInfo`.
//!
//! To add a provider: create a module with a `Descriptor` and a `Provider` impl,
//! add an id to `ProviderId`, and register it in `registry()`.

pub mod antigravity;
pub mod claude;
pub mod cli;
pub mod codex;
pub mod gemini;
pub mod http;
pub mod kiro;

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::core::state::{ProviderId, SetupAction, UsageState};
use crate::monitor::process::MatchRules;

pub struct Descriptor {
    pub id: ProviderId,
    pub display_name: &'static str,
    pub rules: MatchRules,
    pub install: InstallHints,
}

/// How to tell that a tool is on this machine even when it is not running.
pub struct InstallHints {
    /// Command names searched on PATH and in the usual install folders.
    pub commands: &'static [&'static str],
    /// Desktop app names (`<name>.app` on macOS, `Programs\<name>\<name>.exe` on Windows).
    pub apps: &'static [&'static str],
    /// Files or folders in the home directory that the tool creates on first use.
    pub home_markers: &'static [&'static str],
}

/// True when the tool is installed or has been used on this machine.
pub fn is_installed(d: &Descriptor, cli_path: Option<&str>) -> bool {
    if cli_path.is_some_and(|p| std::path::Path::new(p).is_file()) {
        return true;
    }
    if d.install.commands.iter().any(|c| cli::locate(c, None).is_some()) {
        return true;
    }
    if d.install
        .apps
        .iter()
        .any(|a| crate::platform::process::app_installed(a))
    {
        return true;
    }
    crate::platform::home_dir().is_some_and(|home| d.install.home_markers.iter().any(|m| home.join(m).exists()))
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

    /// An action the user can take to make usage available (shown as a button).
    fn setup(&self) -> Option<SetupAction> {
        None
    }

    /// Stop any background work (e.g. kill a running CLI query).
    fn shutdown(&mut self) {}
}

pub fn registry() -> Vec<Box<dyn Provider>> {
    vec![
        Box::new(claude::ClaudeProvider::new()),
        Box::new(kiro::KiroProvider::new()),
        Box::new(antigravity::AntigravityProvider::default()),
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
