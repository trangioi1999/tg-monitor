//! Normalized, OS-independent data model shared by providers, scheduler and UI.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Stable provider identifier, used in settings and history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProviderId {
    Claude,
    Kiro,
    Codex,
    Gemini,
    Antigravity,
}

impl ProviderId {
    pub const ALL: [ProviderId; 5] = [
        ProviderId::Claude,
        ProviderId::Kiro,
        ProviderId::Antigravity,
        ProviderId::Codex,
        ProviderId::Gemini,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ProviderId::Claude => "claude",
            ProviderId::Kiro => "kiro",
            ProviderId::Codex => "codex",
            ProviderId::Gemini => "gemini",
            ProviderId::Antigravity => "antigravity",
        }
    }

    pub fn from_key(key: &str) -> Option<ProviderId> {
        ProviderId::ALL.into_iter().find(|p| p.key() == key)
    }
}

/// Local process activity. This is about running processes, never about account usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Activity {
    pub active_sessions: u32,
}

impl Activity {
    pub fn is_running(&self) -> bool {
        self.active_sessions > 0
    }
}

/// Where a request to stop a session stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum StopState {
    #[default]
    Running,
    /// Asked to stop; waiting for the process to exit.
    Stopping,
    /// It could not be stopped. The string says why, for the user.
    Failed(String),
}

/// One running session of an agent: the top-most process of its process tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub pid: u32,
    /// Seconds since the Unix epoch (0 when unknown). Identifies the process with `pid`.
    pub start_time: u64,
    /// The folder the session works in, when the OS lets us read it.
    pub cwd: Option<std::path::PathBuf>,
    /// The terminal or editor it runs in ("Windows Terminal", "VS Code").
    pub host: Option<String>,
    pub stop: StopState,
    /// The session's own name (Claude Code: `--name`, `/rename` or its title).
    pub name: Option<String>,
    /// How full its context window is, from Claude Code's status line (Claude only).
    pub context: Option<ContextUsage>,
    /// What it is doing now, from the tail of its transcript (Claude only).
    pub activity: Option<SessionActivity>,
}

/// What a session is doing, and since when.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionActivity {
    pub step: SessionStep,
    /// Unix seconds when this step began.
    pub since: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SessionStep {
    /// A tool is running: "Cloning the repo", "Reading main.rs".
    Tool(String),
    /// Between tools: the model is working on its next step.
    Thinking,
    /// The turn is over, or the agent asked something: it needs the user.
    Waiting(Option<String>),
}

/// A session's context window, as its agent reported it after its last reply.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ContextUsage {
    /// "Opus", when the agent reports it.
    pub model: Option<String>,
    /// 0–100, as the agent computes it (Claude Code: against the auto-compact window).
    pub used_percentage: f64,
    /// Tokens in the context now, and the model's window size. 0 when the agent
    /// does not report them (Kiro CLI gives a percentage, and not always the window).
    pub used_tokens: u64,
    pub window_tokens: u64,
    /// Unix seconds of the reply it describes.
    pub updated_at: i64,
}

impl Session {
    pub fn started(&self) -> Option<SystemTime> {
        (self.start_time > 0).then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(self.start_time))
    }
}

/// Length of an account usage window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsagePeriod {
    FiveHours,
    Weekly,
    Daily,
    Monthly,
    Other,
}

/// Where a usage figure came from, so the UI can say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageSource {
    /// Claude Code's documented statusLine `rate_limits` payload.
    ClaudeStatusLine,
    /// Output of the `kiro-cli` `/usage` command.
    KiroCli,
    /// Claude account usage, read with Claude Code's own sign-in.
    ClaudeAccount,
    /// Kiro account usage limits, read with Kiro's own sign-in.
    KiroAccount,
    /// Model quota printed by Antigravity's own CLI (`agy usage`).
    AntigravityLocal,
}

/// One account usage window. A percentage is always backed by a real source.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageWindow {
    pub label: &'static str,
    pub period: UsagePeriod,
    pub used: Option<f64>,
    pub limit: Option<f64>,
    /// 0–100. It can go above 100 when a provider reports overage.
    pub percentage: f64,
    pub resets_at: Option<SystemTime>,
    /// Reset text from the source when no exact instant is known (e.g. "01/01").
    pub reset_label: Option<String>,
    pub source: UsageSource,
}

impl UsageWindow {
    /// Uses `used / limit` when both are known and the limit is positive.
    /// Returns `None` otherwise, so no percentage is ever made up.
    pub fn percentage_of(used: f64, limit: f64) -> Option<f64> {
        (limit > 0.0 && used.is_finite() && limit.is_finite() && used >= 0.0).then(|| used / limit * 100.0)
    }

    /// The window has ended, so its figure no longer describes the current period.
    pub fn is_expired(&self, now: SystemTime) -> bool {
        self.resets_at.is_some_and(|r| r <= now)
    }

    /// A pool on top of the plan's limits (extra-usage spend, bonus credits):
    /// using it up does not stop the agent.
    pub fn is_add_on(&self) -> bool {
        matches!(self.label, "Spend" | "Bonus")
    }
}

/// Account usage state of a provider.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum UsageState {
    /// Not attempted yet.
    #[default]
    NotChecked,
    /// Real data could not be obtained. The string says why, for the user.
    Unavailable(String),
    Available {
        windows: Vec<UsageWindow>,
        /// When the source produced the data (not when we read it).
        as_of: SystemTime,
        /// Plan or account label when the source gives one (e.g. "KIRO PRO").
        plan: Option<String>,
        /// Extra detail lines for the tooltip (e.g. bonus credits). A line that
        /// starts with [`SHOWN_NOTE`] is also shown under the usage in the widget.
        notes: Vec<String>,
    },
}

/// Marks a note the widget shows under the usage (without the mark).
pub const SHOWN_NOTE: char = '!';

impl UsageState {
    pub fn as_of(&self) -> Option<SystemTime> {
        match self {
            UsageState::Available { as_of, .. } => Some(*as_of),
            _ => None,
        }
    }

    /// The note the widget shows under the usage, if any.
    pub fn shown_note(&self) -> Option<&str> {
        match self {
            UsageState::Available { notes, .. } => notes.iter().find_map(|n| n.strip_prefix(SHOWN_NOTE)),
            _ => None,
        }
    }

    pub fn windows(&self) -> &[UsageWindow] {
        match self {
            UsageState::Available { windows, .. } => windows,
            _ => &[],
        }
    }

    /// The window the UI headlines: the provider's first real limit (Claude's
    /// 5-hour window), unless a later one is used up, since that one is what stops
    /// the agent then. Pools that add to a limit rather than cap it (Claude's
    /// extra-usage spend, Kiro's bonus credits) only headline when nothing else is there.
    pub fn primary(&self) -> Option<&UsageWindow> {
        let windows = self.windows();
        let mut limits = windows.iter().filter(|w| !w.is_add_on());
        let first = limits.next();
        limits
            .find(|w| w.percentage >= 100.0)
            .or(first)
            .or_else(|| windows.first())
    }
}

/// Something the user can do to make a provider's usage available, offered as a
/// button on its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupAction {
    /// Add TG Monitor's status line bridge to Claude Code's settings.
    ConnectClaude,
    /// Kiro is on this machine, but its CLI (the usage source) is not.
    InstallKiroCli,
    /// Kiro CLI is installed but not signed in.
    SignInKiro,
}

impl SetupAction {
    pub fn label(self) -> &'static str {
        match self {
            SetupAction::ConnectClaude => "Connect",
            SetupAction::InstallKiroCli => "Get CLI",
            SetupAction::SignInKiro => "Sign in",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderStatus {
    pub id: ProviderId,
    pub display_name: &'static str,
    pub activity: Activity,
    /// The running sessions, oldest first. Its length is `activity.active_sessions`.
    pub sessions: Vec<Session>,
    pub usage: UsageState,
    /// The tool is installed or has been used on this machine.
    pub installed: bool,
    /// Action that would make usage available, when there is one.
    pub setup: Option<SetupAction>,
    /// Last time the usage source was checked successfully or not.
    pub last_updated: Option<SystemTime>,
}

/// Resource usage of this application.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SelfMetrics {
    /// Physical memory attributed to the process: the working set on Windows,
    /// the phys footprint on macOS (what Activity Monitor shows).
    pub memory_bytes: u64,
    /// CPU over the last interval, normalized to all cores (0–100).
    pub cpu_percent: f32,
}

/// The whole machine's load, for the widget's bottom bar.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MachineMetrics {
    /// CPU busy time over the last scan interval, all cores (0–100). `None` until
    /// two samples exist.
    pub cpu_percent: Option<f32>,
    pub memory_used: u64,
    pub memory_total: u64,
}

/// Everything the UI needs, produced by the monitor worker.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub providers: Vec<ProviderStatus>,
    pub metrics: SelfMetrics,
    pub machine: MachineMetrics,
    pub taken_at: SystemTime,
    /// Duration of the last process scan, for diagnostics and the bench report.
    pub scan_duration: Duration,
}

impl Snapshot {
    pub fn empty(providers: Vec<ProviderStatus>) -> Snapshot {
        Snapshot {
            providers,
            metrics: SelfMetrics::default(),
            machine: MachineMetrics::default(),
            taken_at: SystemTime::now(),
            scan_duration: Duration::ZERO,
        }
    }

    pub fn total_active(&self) -> u32 {
        self.providers.iter().map(|p| p.activity.active_sessions).sum()
    }

    pub fn provider(&self, id: ProviderId) -> Option<&ProviderStatus> {
        self.providers.iter().find(|p| p.id == id)
    }

    pub fn session(&self, pid: u32) -> Option<(ProviderId, &Session)> {
        self.providers
            .iter()
            .find_map(|p| p.sessions.iter().find(|s| s.pid == pid).map(|s| (p.id, s)))
    }
}

pub type SharedSnapshot = Arc<Snapshot>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentage_requires_positive_limit() {
        assert_eq!(UsageWindow::percentage_of(25.0, 50.0), Some(50.0));
        assert_eq!(UsageWindow::percentage_of(0.0, 50.0), Some(0.0));
        assert_eq!(UsageWindow::percentage_of(10.0, 0.0), None);
        assert_eq!(UsageWindow::percentage_of(-1.0, 10.0), None);
        assert_eq!(UsageWindow::percentage_of(f64::NAN, 10.0), None);
        // Overage is reported, not clamped.
        assert_eq!(UsageWindow::percentage_of(60.0, 50.0), Some(120.0));
    }

    #[test]
    fn primary_is_the_first_limit_unless_another_is_used_up() {
        let w = |label, pct| UsageWindow {
            label,
            period: UsagePeriod::Other,
            used: None,
            limit: None,
            percentage: pct,
            resets_at: None,
            reset_label: None,
            source: UsageSource::ClaudeStatusLine,
        };
        let state = |windows| UsageState::Available {
            windows,
            as_of: SystemTime::UNIX_EPOCH,
            plan: None,
            notes: vec![],
        };
        // The 5-hour window headlines, even below a busier week.
        let s = state(vec![w("5-hour", 10.0), w("Weekly", 92.0)]);
        assert_eq!(s.primary().unwrap().label, "5-hour");
        // A used-up week stops the agent: it headlines then.
        let s = state(vec![w("5-hour", 10.0), w("Weekly", 100.0)]);
        assert_eq!(s.primary().unwrap().label, "Weekly");
        // Add-on pools never outrank a real limit, but headline when alone.
        let s = state(vec![w("5-hour", 20.0), w("Spend", 100.0)]);
        assert_eq!(s.primary().unwrap().label, "5-hour");
        let s = state(vec![w("Bonus", 30.0)]);
        assert_eq!(s.primary().unwrap().label, "Bonus");
    }

    #[test]
    fn provider_keys_round_trip() {
        for id in ProviderId::ALL {
            assert_eq!(ProviderId::from_key(id.key()), Some(id));
        }
        assert_eq!(ProviderId::from_key("nope"), None);
    }

    #[test]
    fn expired_window() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let mut w = UsageWindow {
            label: "5-hour",
            period: UsagePeriod::FiveHours,
            used: None,
            limit: None,
            percentage: 10.0,
            resets_at: Some(now - Duration::from_secs(1)),
            reset_label: None,
            source: UsageSource::ClaudeStatusLine,
        };
        assert!(w.is_expired(now));
        w.resets_at = Some(now + Duration::from_secs(1));
        assert!(!w.is_expired(now));
        w.resets_at = None;
        assert!(!w.is_expired(now));
    }

    #[test]
    fn total_active_sums_sessions() {
        let mk = |id, n| ProviderStatus {
            id,
            display_name: "x",
            activity: Activity { active_sessions: n },
            sessions: Vec::new(),
            usage: UsageState::NotChecked,
            installed: true,
            setup: None,
            last_updated: None,
        };
        let s = Snapshot::empty(vec![
            mk(ProviderId::Claude, 2),
            mk(ProviderId::Kiro, 1),
            mk(ProviderId::Codex, 0),
        ]);
        assert_eq!(s.total_active(), 3);
        assert!(!s.provider(ProviderId::Codex).unwrap().activity.is_running());
    }
}
