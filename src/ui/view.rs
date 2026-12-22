//! View model: everything the widget displays, already formatted.
//! Computing it is cheap. A redraw happens only when it differs from the previous one.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::core::config::{FooterMode, Settings};
use std::path::Path;

use crate::core::state::{
    ContextUsage, MachineMetrics, ProviderId, ProviderStatus, Session, SessionActivity, SessionStep, SetupAction,
    Snapshot, StopState, UsagePeriod, UsageState, UsageWindow,
};

#[derive(Debug, Clone, PartialEq)]
pub enum RowStatus {
    Running(u32),
    Idle,
}

/// One line of the meter grid: "5 hours ▬▬▬ 68% 2h 14m".
#[derive(Debug, Clone, PartialEq)]
pub struct MeterView {
    pub label: String,
    /// 0.0–1.0 fill.
    pub fraction: f32,
    pub percentage: f64,
    pub value: String,
    /// Time left until the window resets ("in 2h 14m"), or its reset date.
    pub reset: String,
    /// This window is the one the ring shows (only marked when there are several).
    pub headline: bool,
}

/// "650 / 1,000 credits · Resets Jan 1".
#[derive(Debug, Clone, PartialEq)]
pub struct CreditsView {
    pub used: String,
    pub limit: String,
    pub unit: &'static str,
    pub reset: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RingView {
    pub fraction: f32,
    pub percentage: f64,
    pub label: String,
}

/// A row's setup offer: why usage is missing, the button, and what it does.
#[derive(Debug, Clone, PartialEq)]
pub struct SetupView {
    pub action: SetupAction,
    pub status: &'static str,
    pub button: &'static str,
    /// Filled (primary) button, else outlined.
    pub primary: bool,
    /// The button opens something outside the app (shows ↗).
    pub external: bool,
    pub hint: &'static str,
    /// Shown after the hint in the monospace font ("kiro-cli login").
    pub hint_code: Option<&'static str>,
}

impl SetupView {
    pub fn of(action: SetupAction) -> SetupView {
        match action {
            SetupAction::ConnectClaude => SetupView {
                action,
                status: "Usage not connected",
                button: "Connect",
                primary: true,
                external: false,
                hint: "Adds a status line to Claude Code so the monitor can read your 5-hour and weekly limits. Your old settings are backed up.",
                hint_code: None,
            },
            SetupAction::SignInKiro => SetupView {
                action,
                status: "Not signed in",
                button: "Sign in",
                primary: false,
                external: true,
                hint: "Opens a terminal with",
                hint_code: Some("kiro-cli login"),
            },
            SetupAction::InstallKiroCli => SetupView {
                action,
                status: "Kiro CLI not installed",
                button: "Get CLI",
                primary: false,
                external: true,
                hint: "Credits are read with Kiro CLI. Opens its install page.",
                hint_code: None,
            },
        }
    }
}

/// Where a session row stands.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionRowState {
    Running,
    Stopping,
    /// It could not be stopped, and why.
    Failed(String),
}

/// One line of a provider's session list.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionView {
    pub pid: u32,
    /// The session's name, else its project folder ("tg-monitor", numbered when two share it).
    pub title: String,
    /// Where it runs and the folder: "Windows Terminal · ~/code/tg-monitor",
    /// or for a named session "tg-monitor · Windows Terminal".
    pub detail: String,
    /// The project folder's name, for the context card.
    pub project: String,
    /// How long it has run: "42m", "2h 5m".
    pub uptime: String,
    pub state: SessionRowState,
    /// The folder is known, so "Open folder" can be offered.
    pub has_folder: bool,
    /// The context ring. `None` for agents that do not report context.
    pub context: Option<ContextRing>,
    /// What it is doing now (Claude), shown in place of `detail`.
    pub activity: Option<ActivityView>,
}

/// "Cloning the repo · 8s", "Waiting for you · 3m".
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityView {
    pub kind: ActivityKind,
    pub label: String,
    /// How long this step has lasted.
    pub elapsed: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Working,
    Thinking,
    /// It needs the user: the turn ended or it asked something.
    Waiting,
}

impl ActivityView {
    pub fn of(a: &SessionActivity, now: SystemTime) -> ActivityView {
        let now_s = now.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let elapsed = format_elapsed((now_s - a.since).max(0) as u64);
        let (kind, label) = match &a.step {
            SessionStep::Tool(l) => (ActivityKind::Working, l.clone()),
            SessionStep::Thinking => (ActivityKind::Thinking, "Thinking".to_owned()),
            SessionStep::Waiting(why) => (
                ActivityKind::Waiting,
                why.clone().unwrap_or_else(|| "Waiting for you".to_owned()),
            ),
        };
        ActivityView { kind, label, elapsed }
    }
}

/// "8s", "4m", "1h 5m": how long a step has lasted.
pub fn format_elapsed(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h {}m", secs / 3600, (secs / 60) % 60),
    }
}

/// How full the context ring is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextLevel {
    /// Under 60%.
    Ok,
    /// 60–85%.
    Warn,
    /// Over 85%: Claude Code compacts soon.
    High,
}

/// A session's context ring, and the card shown on hover or click.
#[derive(Debug, Clone, PartialEq)]
pub enum ContextRing {
    /// The agent reports context, but this session has not replied yet
    /// (or the status line is not connected): a dashed ring.
    Waiting,
    Known(ContextView),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContextView {
    pub fraction: f32,
    /// "81", inside the ring.
    pub label: String,
    pub level: ContextLevel,
    pub model: Option<String>,
    /// "81% used".
    pub used: String,
    /// "322.5K / 400K", or "200K window" when only that is known. May be empty.
    pub tokens: String,
    /// "77.5K", or "91%" when the tokens are not known.
    pub free: String,
    /// "2m ago".
    pub updated: String,
}

impl ContextView {
    pub fn of(c: &ContextUsage, now: SystemTime) -> ContextView {
        let pct = c.used_percentage.clamp(0.0, 100.0);
        let at = UNIX_EPOCH + Duration::from_secs(c.updated_at.max(0) as u64);
        let age = now.duration_since(at).unwrap_or_default();
        ContextView {
            fraction: (pct / 100.0) as f32,
            label: format!("{:.0}", pct.round()),
            // By the number shown, so "60" is never green.
            level: if pct.round() > 85.0 {
                ContextLevel::High
            } else if pct.round() >= 60.0 {
                ContextLevel::Warn
            } else {
                ContextLevel::Ok
            },
            model: c.model.clone(),
            used: format!("{} used", format_percentage(pct)),
            tokens: match (c.used_tokens, c.window_tokens) {
                (_, 0) => String::new(),
                (0, window) => format!("{} window", format_tokens(window)),
                (used, window) => format!("{} / {}", format_tokens(used), format_tokens(window)),
            },
            free: if c.used_tokens == 0 || c.window_tokens == 0 {
                format!("{:.0}%", 100.0 - pct.round())
            } else {
                format_tokens(c.window_tokens.saturating_sub(c.used_tokens))
            },
            updated: if age < Duration::from_secs(60) {
                "just now".into()
            } else {
                format!("{} ago", format_countdown(age))
            },
        }
    }
}

/// "950", "12.4K", "322.5K", "1M", "1.2M".
pub fn format_tokens(n: u64) -> String {
    fn short(v: f64, unit: &str) -> String {
        let s = format!("{v:.1}");
        format!("{}{unit}", s.strip_suffix(".0").unwrap_or(&s))
    }
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => short(n as f64 / 1_000.0, "K"),
        _ => short(n as f64 / 1_000_000.0, "M"),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    pub id: ProviderId,
    pub name: String,
    /// Plan from the usage source ("PRO"). Never guessed.
    pub tag: Option<String>,
    pub status: RowStatus,
    pub ring: Option<RingView>,
    pub meters: Vec<MeterView>,
    pub credits: Option<CreditsView>,
    /// Why usage is missing, or "Checking usage…".
    pub note: Option<String>,
    pub setup: Option<SetupView>,
    /// The running sessions, oldest first.
    pub sessions: Vec<SessionView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IdleGroupView {
    pub ids: Vec<ProviderId>,
    pub names: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FooterView {
    Machine {
        cpu: String,
        cpu_fraction: f32,
        ram: String,
        ram_fraction: f32,
    },
    App {
        memory: String,
        cpu: String,
        updated: Option<String>,
    },
}

/// A line of the pill's hover card for a provider other than the pill's own.
#[derive(Debug, Clone, PartialEq)]
pub struct CardRow {
    pub id: ProviderId,
    pub title: String,
    pub value: String,
}

/// One provider pinned in the pill: its icon and headline percentage.
#[derive(Debug, Clone, PartialEq)]
pub struct PillPin {
    pub provider: ProviderId,
    pub percentage: Option<String>,
    pub fraction: Option<f32>,
    pub bar_percentage: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompactView {
    pub provider: ProviderId,
    /// Every pinned provider shown, in the user's order (at least one).
    pub pins: Vec<PillPin>,
    pub active: u32,
    pub percentage: Option<String>,
    pub fraction: Option<f32>,
    pub bar_percentage: f64,
    /// Hover card: "Claude · 2 sessions", its meters or credits, then the other providers.
    pub card_title: String,
    pub card_meters: Vec<MeterView>,
    pub card_line: Option<String>,
    pub others: Vec<CardRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewModel {
    pub active_total: u32,
    pub rows: Vec<RowView>,
    pub idle_group: Option<IdleGroupView>,
    pub footer: FooterView,
    pub compact: CompactView,
    /// Tray icon tooltip.
    pub tooltip: String,
}

/// Providers with a usage source: once found on the machine they get a full row,
/// even when idle, so their limits stay visible.
const WITH_USAGE: [ProviderId; 3] = [ProviderId::Claude, ProviderId::Kiro, ProviderId::Antigravity];

pub fn format_memory(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 100.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB").replace(".0 MB", " MB")
    }
}

pub fn format_cpu(percent: f32) -> String {
    if percent < 10.0 {
        format!("{percent:.1}%")
    } else {
        format!("{percent:.0}%")
    }
}

/// "11.2 / 16 GB": used with one decimal, the total rounded as people quote it.
pub fn format_ram(used: u64, total: u64) -> String {
    let gib = |b: u64| b as f64 / (1024.0 * 1024.0 * 1024.0);
    let t = gib(total);
    let total_s = if t >= 10.0 {
        format!("{:.0}", t.round())
    } else {
        format!("{t:.1}").trim_end_matches(".0").to_owned()
    };
    format!("{:.1} / {total_s} GB", gib(used))
}

pub fn format_percentage(p: f64) -> String {
    format!("{:.0}%", p.round())
}

/// "2h 14m", "3d 4h", "12m", "<1m".
pub fn format_countdown(d: Duration) -> String {
    let mins = d.as_secs() / 60;
    let (days, hours, m) = (mins / 1440, (mins / 60) % 24, mins % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        "<1m".into()
    }
}

/// Local wall-clock "HH:MM:SS" for `t`, given the local UTC offset in seconds.
pub fn format_clock(t: SystemTime, utc_offset_secs: i32) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + utc_offset_secs as i64;
    let day = secs.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", day / 3600, (day / 60) % 60, day % 60)
}

/// "650", "1,000", "42.5".
pub fn format_amount(v: f64) -> String {
    let rounded = (v * 10.0).round() / 10.0;
    let int = rounded.trunc() as i64;
    let mut digits = int.abs().to_string();
    let mut out = String::new();
    while digits.len() > 3 {
        let tail = digits.split_off(digits.len() - 3);
        out = format!(",{tail}{out}");
    }
    out = format!("{}{digits}{out}", if int < 0 { "-" } else { "" });
    let frac = (rounded - rounded.trunc()).abs();
    if frac >= 0.05 {
        out.push_str(&format!(".{}", (frac * 10.0).round() as u8));
    }
    out
}

/// Kiro prints reset dates as MM/DD ("01/01"). Shown as "Jan 1"; anything else as given.
pub fn format_reset_date(label: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parts: Vec<&str> = label.trim().split('/').collect();
    if let [m, d] = parts.as_slice()
        && let (Ok(m), Ok(d)) = (m.parse::<usize>(), d.parse::<u32>())
        && (1..=12).contains(&m)
        && (1..=31).contains(&d)
    {
        return format!("{} {d}", MONTHS[m - 1]);
    }
    label.trim().to_owned()
}

/// "KIRO PRO+" → "PRO+": the plan without the product name.
fn plan_tag(plan: &str, provider_name: &str) -> Option<String> {
    let mut words: Vec<&str> = plan.split_whitespace().collect();
    if words.len() > 1 && words[0].eq_ignore_ascii_case(provider_name.split_whitespace().next().unwrap_or("")) {
        words.remove(0);
    }
    let tag = words.join(" ").to_uppercase();
    (!tag.is_empty() && tag.chars().count() <= 10).then_some(tag)
}

fn reset_of(w: &UsageWindow, now: SystemTime) -> String {
    match (w.resets_at, &w.reset_label) {
        (Some(r), _) => format_countdown(r.duration_since(now).unwrap_or_default()),
        (None, Some(label)) => format_reset_date(label),
        (None, None) => String::new(),
    }
}

fn meter_for(w: &UsageWindow, now: SystemTime) -> MeterView {
    let label = match w.period {
        // A model family's own window ("Gemini 5h") keeps its name.
        UsagePeriod::FiveHours if !w.label.starts_with("Gemini") && !w.label.starts_with("Claude/GPT") => {
            "5 hours".to_string()
        }
        UsagePeriod::Weekly if w.label == "Weekly" => "Week".to_string(),
        _ => w.label.to_string(),
    };
    let value = match (w.used, w.limit, w.label) {
        (Some(u), Some(l), "Spend") => format!("${u:.0}/${l:.0}"),
        _ => format_percentage(w.percentage),
    };
    // A countdown says what it counts to: "in 2h 14m". A date stays as it is.
    let reset = match w.resets_at {
        Some(_) => format!("in {}", reset_of(w, now)),
        None => reset_of(w, now),
    };
    MeterView {
        label,
        fraction: (w.percentage / 100.0).clamp(0.0, 1.0) as f32,
        percentage: w.percentage,
        value,
        reset,
        headline: false,
    }
}

fn credits_for(w: &UsageWindow) -> Option<CreditsView> {
    let (used, limit) = (w.used?, w.limit?);
    if w.label == "Spend" {
        return None;
    }
    Some(CreditsView {
        used: format_amount(used),
        limit: format_amount(limit),
        unit: "credits",
        reset: w
            .reset_label
            .as_deref()
            .map(|l| format!("Resets {}", format_reset_date(l))),
    })
}

/// A folder for display: the home folder shown as `~`, with `/` separators on
/// macOS and `\` on Windows, as the OS writes them.
pub fn display_path(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rest) = path.strip_prefix(home)
    {
        let rest = rest.to_string_lossy();
        if rest.is_empty() {
            return "~".into();
        }
        return format!("~{}{rest}", std::path::MAIN_SEPARATOR);
    }
    path.to_string_lossy().into_owned()
}

fn session_title(s: &Session, home: Option<&Path>) -> String {
    let Some(cwd) = &s.cwd else {
        return format!("Session {}", s.pid);
    };
    if home == Some(cwd.as_path()) {
        return "~".into();
    }
    cwd.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| display_path(cwd, home))
}

pub fn sessions_for(p: &ProviderStatus, now: SystemTime, home: Option<&Path>) -> Vec<SessionView> {
    let mut seen: Vec<String> = Vec::new();
    p.sessions
        .iter()
        .map(|s| {
            let folder_title = session_title(s, home);
            let project = folder_title.clone();
            let (title, detail) = match &s.name {
                // A named session: its name, then the project folder and where it runs.
                Some(name) => {
                    let detail = match s.host.as_deref() {
                        Some(h) if s.cwd.is_some() => format!("{folder_title} · {h}"),
                        Some(h) => h.to_owned(),
                        None if s.cwd.is_some() => folder_title,
                        None => format!("PID {}", s.pid),
                    };
                    (name.clone(), detail)
                }
                // Unnamed: the folder (numbered when two share it), then where it runs and the path.
                None => {
                    let n = seen.iter().filter(|t| **t == folder_title).count();
                    seen.push(folder_title.clone());
                    let title = if n > 0 {
                        format!("{folder_title} #{}", n + 1)
                    } else {
                        folder_title
                    };
                    let folder = s.cwd.as_deref().map(|c| display_path(c, home));
                    let detail = match (s.host.as_deref(), folder) {
                        (Some(h), Some(f)) => format!("{h} · {f}"),
                        (Some(h), None) => h.to_owned(),
                        (None, Some(f)) => f,
                        (None, None) => format!("PID {}", s.pid),
                    };
                    (title, detail)
                }
            };
            SessionView {
                pid: s.pid,
                title,
                detail,
                project,
                uptime: s
                    .started()
                    .map(|t| format_countdown(now.duration_since(t).unwrap_or_default()))
                    .unwrap_or_default(),
                state: match &s.stop {
                    StopState::Running => SessionRowState::Running,
                    StopState::Stopping => SessionRowState::Stopping,
                    StopState::Failed(why) => SessionRowState::Failed(why.clone()),
                },
                has_folder: s.cwd.is_some(),
                context: match &s.context {
                    Some(c) => Some(ContextRing::Known(ContextView::of(c, now))),
                    None if p.id == ProviderId::Claude => Some(ContextRing::Waiting),
                    None => None,
                },
                activity: s.activity.as_ref().map(|a| ActivityView::of(a, now)),
            }
        })
        .collect()
}

fn sessions_text(n: u32) -> String {
    match n {
        1 => "1 session".into(),
        n => format!("{n} sessions"),
    }
}

fn row_for(p: &ProviderStatus, now: SystemTime, home: Option<&Path>) -> RowView {
    let status = if p.activity.is_running() {
        RowStatus::Running(p.activity.active_sessions)
    } else {
        RowStatus::Idle
    };
    let mut row = RowView {
        id: p.id,
        name: p.display_name.to_string(),
        tag: None,
        status,
        ring: None,
        meters: Vec::new(),
        credits: None,
        note: None,
        setup: None,
        sessions: sessions_for(p, now, home),
    };
    match &p.usage {
        UsageState::Available { windows, plan, .. } => {
            // The ring shows the limit closest to running out, not just the first.
            let primary = p.usage.primary().unwrap_or(&windows[0]);
            row.tag = plan.as_deref().and_then(|pl| plan_tag(pl, p.display_name));
            row.ring = Some(RingView {
                fraction: (primary.percentage / 100.0).clamp(0.0, 1.0) as f32,
                percentage: primary.percentage,
                label: format_percentage(primary.percentage),
            });
            // Credits (Kiro) read better as amounts. Percent windows go in the meter grid.
            match credits_for(&windows[0]) {
                Some(c) if windows.len() == 1 => row.credits = Some(c),
                _ => {
                    row.meters = windows
                        .iter()
                        .map(|w| MeterView {
                            headline: windows.len() > 1 && std::ptr::eq(w, primary),
                            ..meter_for(w, now)
                        })
                        .collect()
                }
            }
            row.note = p.usage.shown_note().map(|n| match p.usage.as_of() {
                Some(t) if now.duration_since(t).is_ok_and(|d| d >= Duration::from_secs(600)) => {
                    format!(
                        "{n} Updated {} ago.",
                        format_countdown(now.duration_since(t).unwrap_or_default())
                    )
                }
                _ => n.to_owned(),
            });
        }
        UsageState::Unavailable(_) if p.setup.is_some() => row.setup = p.setup.map(SetupView::of),
        UsageState::Unavailable(reason) => row.note = Some(reason.clone()),
        UsageState::NotChecked => row.note = Some("Checking usage…".into()),
    }
    row
}

fn card_value(row: &RowView) -> String {
    if let Some(c) = &row.credits {
        format!("{} / {}", c.used, c.limit)
    } else if let Some(r) = &row.ring {
        r.label.clone()
    } else if let Some(s) = &row.setup {
        s.status.to_owned()
    } else {
        "—".into()
    }
}

fn card_title(row: &RowView) -> String {
    match row.status {
        RowStatus::Running(n) => format!("{} · {}", row.name, sessions_text(n)),
        RowStatus::Idle => format!("{} · idle", row.name),
    }
}

fn tooltip_line(p: &ProviderStatus, now: SystemTime) -> String {
    let status = match p.activity.active_sessions {
        0 => "idle".to_string(),
        n => sessions_text(n),
    };
    let usage = match &p.usage {
        UsageState::Available { windows, .. } => windows
            .iter()
            .map(|w| match w.resets_at {
                Some(_) => format!(
                    "{} {} (resets in {})",
                    w.label,
                    format_percentage(w.percentage),
                    reset_of(w, now)
                ),
                None => format!("{} {}", w.label, format_percentage(w.percentage)),
            })
            .collect::<Vec<_>>()
            .join(", "),
        UsageState::Unavailable(_) => "usage unavailable".into(),
        UsageState::NotChecked => "checking usage".into(),
    };
    format!("{}: {status}; {usage}", p.display_name)
}

fn footer_for(snapshot: &Snapshot, settings: &Settings, updated: Option<String>) -> FooterView {
    match settings.footer {
        FooterMode::Machine => {
            let MachineMetrics {
                cpu_percent,
                memory_used,
                memory_total,
            } = snapshot.machine;
            FooterView::Machine {
                cpu: cpu_percent.map(|c| format!("{c:.0}%")).unwrap_or_else(|| "—".into()),
                cpu_fraction: cpu_percent.unwrap_or(0.0) / 100.0,
                ram: if memory_total > 0 {
                    format_ram(memory_used, memory_total)
                } else {
                    "—".into()
                },
                ram_fraction: if memory_total > 0 {
                    memory_used as f32 / memory_total as f32
                } else {
                    0.0
                },
            }
        }
        FooterMode::App => FooterView::App {
            memory: format_memory(snapshot.metrics.memory_bytes),
            cpu: format_cpu(snapshot.metrics.cpu_percent),
            updated,
        },
    }
}

impl ViewModel {
    pub fn build(snapshot: &Snapshot, settings: &Settings, now: SystemTime, utc_offset_secs: i32) -> ViewModel {
        let shown: Vec<&ProviderStatus> = snapshot
            .providers
            .iter()
            .filter(|p| !settings.provider(p.id).disabled)
            .collect();
        let home = crate::platform::home_dir();
        let home = home.as_deref();
        let mut rows = Vec::new();
        let mut idle = Vec::new();
        // Only tools found on this machine (installed, used before, or running) are shown.
        for p in &shown {
            let has_usage = matches!(p.usage, UsageState::Available { .. });
            if p.activity.is_running() || has_usage || (p.installed && WITH_USAGE.contains(&p.id)) {
                rows.push(row_for(p, now, home));
            } else if p.installed {
                idle.push(*p);
            }
        }
        let idle_group = (!idle.is_empty()).then(|| IdleGroupView {
            ids: idle.iter().map(|p| p.id).collect(),
            names: idle.iter().map(|p| p.display_name).collect::<Vec<_>>().join(", "),
        });
        let active_total: u32 = shown.iter().map(|p| p.activity.active_sessions).sum();

        // The pill shows the pinned providers that have a row, else the first row.
        let pinned = settings.pill_ids();
        let preferred = pinned.first().copied().unwrap_or(ProviderId::Claude);
        let mut pin_rows: Vec<&RowView> = pinned
            .iter()
            .filter_map(|id| rows.iter().find(|r| r.id == *id))
            .collect();
        if pin_rows.is_empty() {
            pin_rows.extend(rows.first());
        }
        let pins: Vec<PillPin> = pin_rows
            .iter()
            .map(|r| PillPin {
                provider: r.id,
                percentage: r.ring.as_ref().map(|g| g.label.clone()),
                fraction: r.ring.as_ref().map(|g| g.fraction),
                bar_percentage: r.ring.as_ref().map(|g| g.percentage).unwrap_or(0.0),
            })
            .collect();
        let primary_row = pin_rows.first().copied();
        let compact = match primary_row {
            Some(r) => CompactView {
                provider: r.id,
                pins: pins.clone(),
                active: active_total,
                percentage: r.ring.as_ref().map(|g| g.label.clone()),
                fraction: r.ring.as_ref().map(|g| g.fraction),
                bar_percentage: r.ring.as_ref().map(|g| g.percentage).unwrap_or(0.0),
                card_title: card_title(r),
                card_meters: r.meters.clone(),
                card_line: r
                    .credits
                    .as_ref()
                    .map(|c| format!("{} / {} {}", c.used, c.limit, c.unit))
                    .or_else(|| r.setup.as_ref().map(|s| s.status.to_owned()))
                    .or_else(|| r.note.clone()),
                others: rows
                    .iter()
                    .filter(|o| o.id != r.id)
                    .map(|o| CardRow {
                        id: o.id,
                        title: card_title(o),
                        value: card_value(o),
                    })
                    .collect(),
            },
            None => CompactView {
                provider: preferred,
                pins: vec![PillPin {
                    provider: preferred,
                    percentage: None,
                    fraction: None,
                    bar_percentage: 0.0,
                }],
                active: active_total,
                percentage: None,
                fraction: None,
                bar_percentage: 0.0,
                card_title: "No agents found".into(),
                card_meters: Vec::new(),
                card_line: None,
                others: Vec::new(),
            },
        };

        let last_sync = shown
            .iter()
            .filter_map(|p| match &p.usage {
                UsageState::Available { .. } => p.last_updated,
                _ => None,
            })
            .max();
        let updated = last_sync.map(|t| format_clock(t, utc_offset_secs)[..5].to_owned());

        let mut tooltip = format!("TG Monitor: {active_total} active");
        for p in shown.iter().filter(|p| p.installed || p.activity.is_running()) {
            tooltip.push('\n');
            tooltip.push_str(&tooltip_line(p, now));
        }

        ViewModel {
            active_total,
            rows,
            idle_group,
            footer: footer_for(snapshot, settings, updated),
            compact,
            tooltip,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_windows_keep_their_names() {
        let w = |label: &'static str| UsageWindow {
            label,
            period: UsagePeriod::FiveHours,
            used: None,
            limit: None,
            percentage: 10.0,
            resets_at: None,
            reset_label: None,
            source: UsageSource::AntigravityLocal,
        };
        let now = SystemTime::now();
        assert_eq!(meter_for(&w("Gemini 5h"), now).label, "Gemini 5h");
        assert_eq!(meter_for(&w("Claude/GPT 5h"), now).label, "Claude/GPT 5h");
        assert_eq!(meter_for(&w("Session"), now).label, "5 hours");
    }
    use crate::core::state::{Activity, SelfMetrics, UsageSource};

    fn status(id: ProviderId, name: &'static str, sessions: u32, usage: UsageState) -> ProviderStatus {
        ProviderStatus {
            id,
            display_name: name,
            activity: Activity {
                active_sessions: sessions,
            },
            sessions: Vec::new(),
            usage,
            installed: true,
            setup: None,
            last_updated: None,
        }
    }

    fn win(label: &'static str, period: UsagePeriod, pct: f64, resets_in: Option<u64>, now: SystemTime) -> UsageWindow {
        UsageWindow {
            label,
            period,
            used: None,
            limit: None,
            percentage: pct,
            resets_at: resets_in.map(|s| now + Duration::from_secs(s)),
            reset_label: None,
            source: UsageSource::ClaudeStatusLine,
        }
    }

    fn kiro_credits(now: SystemTime) -> UsageState {
        UsageState::Available {
            windows: vec![UsageWindow {
                label: "Credits",
                period: UsagePeriod::Monthly,
                used: Some(650.0),
                limit: Some(1000.0),
                percentage: 65.0,
                resets_at: None,
                reset_label: Some("01/01".into()),
                source: UsageSource::KiroCli,
            }],
            as_of: now,
            plan: Some("KIRO PRO".into()),
            notes: vec![],
        }
    }

    #[test]
    fn formatting() {
        assert_eq!(format_memory(22 * 1024 * 1024), "22 MB");
        assert_eq!(format_memory(22 * 1024 * 1024 + 300 * 1024), "22.3 MB");
        assert_eq!(format_cpu(0.42), "0.4%");
        assert_eq!(format_cpu(12.6), "13%");
        assert_eq!(format_percentage(67.6), "68%");
        assert_eq!(format_countdown(Duration::from_secs(2 * 3600 + 14 * 60 + 5)), "2h 14m");
        assert_eq!(format_countdown(Duration::from_secs(3 * 86400 + 4 * 3600)), "3d 4h");
        assert_eq!(format_countdown(Duration::from_secs(30)), "<1m");
        let t = UNIX_EPOCH + Duration::from_secs(10 * 3600 + 24 * 60 + 12);
        assert_eq!(format_clock(t, 0), "10:24:12");
        assert_eq!(format_clock(t, 7 * 3600), "17:24:12");
        assert_eq!(format_clock(t, -11 * 3600), "23:24:12");
        assert_eq!(format_amount(650.0), "650");
        assert_eq!(format_amount(1000.0), "1,000");
        assert_eq!(format_amount(1234567.0), "1,234,567");
        assert_eq!(format_amount(42.5), "42.5");
        assert_eq!(format_reset_date("01/01"), "Jan 1");
        assert_eq!(format_reset_date("12/15"), "Dec 15");
        assert_eq!(format_reset_date("soon"), "soon");
        let gib = 1024 * 1024 * 1024u64;
        assert_eq!(format_ram(gib * 112 / 10, gib * 16), "11.2 / 16 GB");
        assert_eq!(format_ram(gib * 3, gib * 8), "3.0 / 8 GB");
        assert_eq!(plan_tag("KIRO PRO", "Kiro").as_deref(), Some("PRO"));
        assert_eq!(plan_tag("KIRO PRO+", "Kiro").as_deref(), Some("PRO+"));
        assert_eq!(plan_tag("Max", "Claude").as_deref(), Some("MAX"));
    }

    #[test]
    fn mockup_rows_ring_meters_credits_and_idle_group() {
        let now = SystemTime::now();
        let snap = Snapshot {
            providers: vec![
                status(
                    ProviderId::Claude,
                    "Claude",
                    2,
                    UsageState::Available {
                        windows: vec![
                            win("5-hour", UsagePeriod::FiveHours, 68.0, Some(8040), now),
                            win("Weekly", UsagePeriod::Weekly, 42.0, Some(86400 * 3 + 39600), now),
                        ],
                        as_of: now,
                        plan: None,
                        notes: vec![],
                    },
                ),
                status(ProviderId::Kiro, "Kiro", 1, kiro_credits(now)),
                status(ProviderId::Codex, "Codex", 0, UsageState::Unavailable("x".into())),
                status(ProviderId::Gemini, "Gemini CLI", 0, UsageState::Unavailable("x".into())),
            ],
            metrics: SelfMetrics {
                memory_bytes: 22 * 1024 * 1024,
                cpu_percent: 0.4,
            },
            machine: MachineMetrics {
                cpu_percent: Some(23.2),
                memory_used: 12_025_908_428,
                memory_total: 17_179_869_184,
            },
            taken_at: now,
            scan_duration: Duration::ZERO,
        };
        let vm = ViewModel::build(&snap, &Settings::default(), now, 0);
        assert_eq!(vm.active_total, 3);
        assert_eq!(vm.rows.len(), 2);
        let claude = &vm.rows[0];
        assert_eq!(claude.tag, None, "no plan from the source, no tag");
        assert_eq!(claude.ring.as_ref().unwrap().label, "68%");
        assert_eq!(claude.status, RowStatus::Running(2));
        let labels: Vec<_> = claude
            .meters
            .iter()
            .map(|m| (m.label.as_str(), m.reset.as_str()))
            .collect();
        assert_eq!(labels, [("5 hours", "in 2h 14m"), ("Week", "in 3d 11h")]);
        let headlines: Vec<_> = claude.meters.iter().map(|m| m.headline).collect();
        assert_eq!(headlines, [true, false], "the ring's window is marked");
        let kiro = &vm.rows[1];
        assert_eq!(kiro.tag.as_deref(), Some("PRO"));
        let c = kiro.credits.as_ref().unwrap();
        assert_eq!(
            (c.used.as_str(), c.limit.as_str(), c.reset.as_deref()),
            ("650", "1,000", Some("Resets Jan 1"))
        );
        assert_eq!(vm.idle_group.as_ref().unwrap().names, "Codex, Gemini CLI");
        assert_eq!(vm.compact.percentage.as_deref(), Some("68%"));
        assert_eq!(vm.compact.card_title, "Claude · 2 sessions");
        assert_eq!(vm.compact.others[0].title, "Kiro · 1 session");
        assert_eq!(vm.compact.others[0].value, "650 / 1,000");
        let FooterView::Machine {
            cpu,
            cpu_fraction,
            ram,
            ram_fraction,
        } = &vm.footer
        else {
            panic!("machine footer expected, got {:?}", vm.footer);
        };
        assert_eq!((cpu.as_str(), ram.as_str()), ("23%", "11.2 / 16 GB"));
        assert!((cpu_fraction - 0.232).abs() < 1e-4 && (ram_fraction - 0.7).abs() < 1e-4);
        let app = ViewModel::build(
            &snap,
            &Settings {
                footer: FooterMode::App,
                ..Settings::default()
            },
            now,
            0,
        );
        assert!(matches!(app.footer, FooterView::App { ref memory, .. } if memory == "22 MB"));
        assert!(vm.tooltip.contains("Claude: 2 sessions; 5-hour 68% (resets in 2h 14m)"));
    }

    #[test]
    fn setup_rows_show_the_offer() {
        let now = SystemTime::now();
        let mut claude = status(ProviderId::Claude, "Claude", 0, UsageState::Unavailable("n".into()));
        claude.setup = Some(SetupAction::ConnectClaude);
        let mut kiro = status(ProviderId::Kiro, "Kiro", 0, UsageState::Unavailable("n".into()));
        kiro.setup = Some(SetupAction::SignInKiro);
        let vm = ViewModel::build(&Snapshot::empty(vec![claude, kiro]), &Settings::default(), now, 0);
        let s = vm.rows[0].setup.as_ref().unwrap();
        assert_eq!(
            (s.status, s.button, s.primary),
            ("Usage not connected", "Connect", true)
        );
        let k = vm.rows[1].setup.as_ref().unwrap();
        assert_eq!(
            (k.button, k.external, k.hint_code),
            ("Sign in", true, Some("kiro-cli login"))
        );
        assert!(vm.rows.iter().all(|r| r.ring.is_none()), "no usage, no ring");
    }

    #[test]
    fn running_unpinned_provider_gets_a_row() {
        let now = SystemTime::now();
        let snap = Snapshot::empty(vec![status(
            ProviderId::Codex,
            "Codex",
            1,
            UsageState::Unavailable("none".into()),
        )]);
        let vm = ViewModel::build(&snap, &Settings::default(), now, 0);
        assert_eq!(vm.rows.len(), 1);
        assert!(vm.idle_group.is_none());
        // Compact falls back to the first provider, without inventing a percentage.
        assert_eq!(vm.compact.provider, ProviderId::Codex);
        assert_eq!(vm.compact.percentage, None);
    }

    #[test]
    fn tools_not_on_this_machine_and_hidden_ones_are_left_out() {
        let now = SystemTime::now();
        let mut kiro = status(ProviderId::Kiro, "Kiro", 0, UsageState::Unavailable("x".into()));
        kiro.installed = false;
        let mut gemini = status(ProviderId::Gemini, "Gemini CLI", 2, UsageState::Unavailable("x".into()));
        gemini.installed = true;
        let mut claude = status(ProviderId::Claude, "Claude", 0, UsageState::Unavailable("n".into()));
        claude.setup = Some(SetupAction::ConnectClaude);
        let snap = Snapshot::empty(vec![
            claude,
            kiro,
            status(ProviderId::Codex, "Codex", 0, UsageState::Unavailable("x".into())),
            gemini,
        ]);
        let mut settings = Settings::default();
        settings.gemini.disabled = true;
        let vm = ViewModel::build(&snap, &settings, now, 0);
        assert_eq!(vm.rows.iter().map(|r| r.id).collect::<Vec<_>>(), [ProviderId::Claude]);
        assert_eq!(vm.idle_group.as_ref().unwrap().ids, [ProviderId::Codex]);
        assert_eq!(vm.active_total, 0, "hidden providers do not count");
    }

    #[test]
    fn view_model_is_stable_for_equal_input() {
        let now = SystemTime::now();
        let snap = Snapshot::empty(vec![status(ProviderId::Claude, "Claude", 0, UsageState::NotChecked)]);
        let a = ViewModel::build(&snap, &Settings::default(), now, 0);
        let b = ViewModel::build(&snap, &Settings::default(), now + Duration::from_secs(1), 0);
        assert_eq!(a, b, "no redraw needed when nothing visible changed");
    }

    #[test]
    fn session_views() {
        use crate::core::state::{Session, StopState};
        use std::path::PathBuf;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(100_000);
        let home = PathBuf::from("/home/u");
        let started = |mins: u64| 100_000 - mins * 60;
        let mut p = status(ProviderId::Claude, "Claude", 4, UsageState::NotChecked);
        p.sessions = vec![
            Session {
                pid: 10,
                start_time: started(42),
                cwd: Some(home.join("code/tg-monitor")),
                host: Some("Windows Terminal".into()),
                stop: StopState::Running,
                name: None,
                context: None,
                activity: None,
            },
            Session {
                pid: 11,
                start_time: started(3),
                cwd: Some(PathBuf::from("/srv/tg-monitor")),
                host: None,
                stop: StopState::Stopping,
                name: None,
                context: None,
                activity: None,
            },
            Session {
                pid: 12,
                start_time: 0,
                cwd: None,
                host: Some("VS Code".into()),
                stop: StopState::Failed("No permission.".into()),
                name: None,
                context: None,
                activity: None,
            },
            Session {
                pid: 13,
                start_time: started(125),
                cwd: Some(home.clone()),
                host: None,
                stop: StopState::Running,
                name: None,
                context: None,
                activity: None,
            },
        ];
        let v = sessions_for(&p, now, Some(&home));
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(v[0].title, "tg-monitor");
        assert_eq!(v[0].detail, format!("Windows Terminal · ~{sep}code/tg-monitor"));
        assert_eq!(v[0].uptime, "42m");
        assert!(v[0].has_folder);
        assert_eq!(v[1].title, "tg-monitor #2", "same folder name is numbered");
        assert_eq!(v[1].detail, "/srv/tg-monitor");
        assert_eq!(v[1].state, SessionRowState::Stopping);
        assert_eq!(v[2].title, "Session 12");
        assert_eq!(v[2].detail, "VS Code");
        assert_eq!(v[2].uptime, "");
        assert!(!v[2].has_folder);
        assert_eq!(v[2].state, SessionRowState::Failed("No permission.".into()));
        assert_eq!(v[3].title, "~");
        assert_eq!(v[3].uptime, "2h 5m");
    }

    #[test]
    fn context_views() {
        assert_eq!(format_tokens(950), "950");
        assert_eq!(format_tokens(12_400), "12.4K");
        assert_eq!(format_tokens(322_500), "322.5K");
        assert_eq!(format_tokens(400_000), "400K");
        assert_eq!(format_tokens(1_000_000), "1M");
        let now = UNIX_EPOCH + Duration::from_secs(10_000);
        let c = ContextUsage {
            model: None,
            used_percentage: 59.6,
            used_tokens: 119_200,
            window_tokens: 200_000,
            updated_at: 10_000 - 300,
        };
        let v = ContextView::of(&c, now);
        assert_eq!((v.label.as_str(), v.level), ("60", ContextLevel::Warn));
        assert_eq!(v.free, "80.8K");
        assert_eq!(v.updated, "5m ago");
        let level = |p| {
            ContextView::of(
                &ContextUsage {
                    used_percentage: p,
                    ..c.clone()
                },
                now,
            )
            .level
        };
        assert_eq!(level(40.0), ContextLevel::Ok);
        assert_eq!(level(85.0), ContextLevel::Warn);
        assert_eq!(level(85.4), ContextLevel::Warn);
        assert_eq!(level(85.6), ContextLevel::High);

        // Kiro CLI gives a percentage, and the window's size only in some versions.
        let kiro = |window| {
            let c = ContextUsage {
                used_percentage: 9.0,
                used_tokens: 0,
                window_tokens: window,
                ..c.clone()
            };
            let v = ContextView::of(&c, now);
            (v.used, v.tokens, v.free)
        };
        assert_eq!(kiro(0), ("9% used".into(), "".into(), "91%".into()));
        assert_eq!(kiro(200_000), ("9% used".into(), "200K window".into(), "91%".into()));

        // Claude sessions always get a ring, waiting until known. Others only when known.
        let mk = |id| {
            let mut p = status(id, "x", 1, UsageState::NotChecked);
            p.sessions = vec![Session {
                pid: 1,
                start_time: 0,
                cwd: None,
                host: None,
                stop: StopState::Running,
                name: None,
                context: None,
                activity: None,
            }];
            p
        };
        assert_eq!(
            sessions_for(&mk(ProviderId::Claude), now, None)[0].context,
            Some(ContextRing::Waiting)
        );
        assert_eq!(sessions_for(&mk(ProviderId::Kiro), now, None)[0].context, None);

        // A named session shows its name, then the folder and the host.
        let mut p = mk(ProviderId::Claude);
        p.sessions[0].name = Some("Fix login bug".into());
        p.sessions[0].cwd = Some("/w/tg-monitor".into());
        p.sessions[0].host = Some("VS Code".into());
        let v = &sessions_for(&p, now, None)[0];
        assert_eq!(
            (v.title.as_str(), v.detail.as_str()),
            ("Fix login bug", "tg-monitor · VS Code")
        );
    }
}
