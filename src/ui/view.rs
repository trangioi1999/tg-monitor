//! View model: everything the widget displays, already formatted.
//! Computing it is cheap. A redraw happens only when it differs from the previous one.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::core::config::Settings;
use crate::core::state::{ProviderId, ProviderStatus, SetupAction, Snapshot, UsagePeriod, UsageState, UsageWindow};

#[derive(Debug, Clone, PartialEq)]
pub enum RowStatus {
    Running(u32),
    Idle,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BarView {
    pub label: String,
    /// 0.0–1.0 fill.
    pub fraction: f32,
    pub value: String,
    pub percentage: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    pub id: ProviderId,
    pub name: String,
    pub status: RowStatus,
    /// Big number on the right ("68%"), or "—" when usage is unavailable.
    pub headline: String,
    /// Caption under the headline ("5h limit", "Credits", "Unavailable").
    pub caption: String,
    pub bars: Vec<BarView>,
    /// A dim line under the bars (reset countdown, or why usage is unavailable).
    pub note: Option<String>,
    /// A button on the row that makes usage available (Connect, Sign in, …).
    pub setup: Option<SetupAction>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IdleGroupView {
    pub ids: Vec<ProviderId>,
    pub names: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompactView {
    pub provider: ProviderId,
    pub active: u32,
    pub percentage: Option<String>,
    pub fraction: Option<f32>,
    pub bar_percentage: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewModel {
    pub active_total: u32,
    pub rows: Vec<RowView>,
    pub idle_group: Option<IdleGroupView>,
    pub memory: String,
    pub cpu: String,
    pub updated: String,
    pub compact: CompactView,
    pub tooltip: String,
}

/// Providers with a usage source: once found on the machine they get a full row,
/// even when idle, so their limits stay visible.
const WITH_USAGE: [ProviderId; 2] = [ProviderId::Claude, ProviderId::Kiro];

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

fn countdown_to(w: &UsageWindow, now: SystemTime) -> Option<String> {
    w.resets_at
        .map(|r| format_countdown(r.duration_since(now).unwrap_or_default()))
}

fn caption_for(w: &UsageWindow) -> String {
    match w.period {
        UsagePeriod::FiveHours => "5h limit".into(),
        UsagePeriod::Weekly if w.label == "Weekly" => "Weekly limit".into(),
        _ => w.label.to_string(),
    }
}

fn bar_for(w: &UsageWindow) -> BarView {
    let label = match w.period {
        UsagePeriod::FiveHours => "5-hour usage".to_string(),
        UsagePeriod::Weekly if w.label == "Weekly" => "Weekly usage".to_string(),
        _ => w.label.to_string(),
    };
    let value = match (w.used, w.limit, w.label) {
        (Some(u), Some(l), "Spend") => format!("${u:.0}/${l:.0}"),
        _ => format_percentage(w.percentage),
    };
    BarView {
        label,
        fraction: (w.percentage / 100.0).clamp(0.0, 1.0) as f32,
        value,
        percentage: w.percentage,
    }
}

fn row_for(p: &ProviderStatus, now: SystemTime) -> RowView {
    let status = if p.activity.is_running() {
        RowStatus::Running(p.activity.active_sessions)
    } else {
        RowStatus::Idle
    };
    let (headline, caption, bars, note) = match &p.usage {
        UsageState::Available { windows, plan, .. } => {
            let primary = &windows[0];
            let bars: Vec<BarView> = windows.iter().map(bar_for).collect();
            let resets: Vec<String> = windows
                .iter()
                .filter_map(|w| {
                    let short = match w.period {
                        UsagePeriod::FiveHours => "5h",
                        _ => w.label,
                    };
                    countdown_to(w, now)
                        .map(|c| (short, c))
                        .or_else(|| w.reset_label.as_ref().map(|d| ("", d.clone())))
                })
                .take(2)
                .enumerate()
                .map(|(k, (short, c))| match (k, short) {
                    (_, "") => format!("Resets on {c}"),
                    (0, _) => format!("{short} resets in {c}"),
                    _ => format!("{short} in {c}"),
                })
                .collect();
            let mut note = resets.join(" · ");
            if let Some(plan) = plan {
                note = if note.is_empty() {
                    plan.clone()
                } else {
                    format!("{plan} · {note}")
                };
            }
            (
                format_percentage(primary.percentage),
                caption_for(primary),
                bars,
                (!note.is_empty()).then_some(note),
            )
        }
        UsageState::Unavailable(reason) if p.setup.is_some() => ("".into(), "".into(), vec![], Some(reason.clone())),
        UsageState::Unavailable(reason) => ("—".into(), "Unavailable".into(), vec![], Some(reason.clone())),
        UsageState::NotChecked => ("—".into(), "Checking…".into(), vec![], None),
    };
    RowView {
        id: p.id,
        name: p.display_name.to_string(),
        status,
        headline,
        caption,
        bars,
        note,
        setup: p.setup,
    }
}

fn tooltip_line(p: &ProviderStatus, now: SystemTime) -> String {
    let status = match p.activity.active_sessions {
        0 => "idle".to_string(),
        1 => "1 session".to_string(),
        n => format!("{n} sessions"),
    };
    let usage = match &p.usage {
        UsageState::Available { windows, .. } => windows
            .iter()
            .map(|w| match countdown_to(w, now) {
                Some(c) => format!("{} {} (resets in {c})", w.label, format_percentage(w.percentage)),
                None => format!("{} {}", w.label, format_percentage(w.percentage)),
            })
            .collect::<Vec<_>>()
            .join(", "),
        UsageState::Unavailable(_) => "usage unavailable".into(),
        UsageState::NotChecked => "checking usage".into(),
    };
    format!("{}: {status}; {usage}", p.display_name)
}

impl ViewModel {
    pub fn build(snapshot: &Snapshot, settings: &Settings, now: SystemTime, utc_offset_secs: i32) -> ViewModel {
        let mut rows = Vec::new();
        let mut idle = Vec::new();
        // Only tools found on this machine (installed, used before, or running) are shown.
        for p in &snapshot.providers {
            let has_usage = matches!(p.usage, UsageState::Available { .. });
            if p.activity.is_running() || has_usage || (p.installed && WITH_USAGE.contains(&p.id)) {
                rows.push(row_for(p, now));
            } else if p.installed {
                idle.push(p);
            }
        }
        let idle_group = (!idle.is_empty()).then(|| IdleGroupView {
            ids: idle.iter().map(|p| p.id).collect(),
            names: idle.iter().map(|p| p.display_name).collect::<Vec<_>>().join(" · "),
        });

        // The pill shows the preferred provider when it is on this machine, else the first shown.
        let preferred = ProviderId::from_key(&settings.primary_provider).unwrap_or(ProviderId::Claude);
        let primary_id = if rows.iter().any(|r| r.id == preferred) {
            preferred
        } else {
            rows.first().map(|r| r.id).unwrap_or(preferred)
        };
        let primary = snapshot.provider(primary_id).or(snapshot.providers.first());
        let primary_window = primary.and_then(|p| p.usage.primary());
        let compact = CompactView {
            provider: primary.map(|p| p.id).unwrap_or(primary_id),
            active: snapshot.total_active(),
            percentage: primary_window.map(|w| format_percentage(w.percentage)),
            fraction: primary_window.map(|w| (w.percentage / 100.0).clamp(0.0, 1.0) as f32),
            bar_percentage: primary_window.map(|w| w.percentage).unwrap_or(0.0),
        };

        let last_sync = snapshot
            .providers
            .iter()
            .filter_map(|p| match &p.usage {
                UsageState::Available { .. } => p.last_updated,
                _ => None,
            })
            .max();

        let mut tooltip = format!("AI Monitor: {} active", snapshot.total_active());
        for p in snapshot
            .providers
            .iter()
            .filter(|p| p.installed || p.activity.is_running())
        {
            tooltip.push('\n');
            tooltip.push_str(&tooltip_line(p, now));
        }
        if let Some(t) = last_sync {
            tooltip.push_str(&format!("\nUsage updated at {}", format_clock(t, utc_offset_secs)));
        }
        tooltip.push_str(&format!(
            "\nAI Monitor itself: {} RAM, {} CPU",
            format_memory(snapshot.metrics.memory_bytes),
            format_cpu(snapshot.metrics.cpu_percent)
        ));

        ViewModel {
            active_total: snapshot.total_active(),
            rows,
            idle_group,
            memory: format_memory(snapshot.metrics.memory_bytes),
            cpu: format_cpu(snapshot.metrics.cpu_percent),
            updated: last_sync
                .map(|t| format_clock(t, utc_offset_secs))
                .unwrap_or_else(|| "—".into()),
            compact,
            tooltip,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::state::{Activity, SelfMetrics, UsageSource};

    fn status(id: ProviderId, name: &'static str, sessions: u32, usage: UsageState) -> ProviderStatus {
        ProviderStatus {
            id,
            display_name: name,
            activity: Activity {
                active_sessions: sessions,
            },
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
    }

    #[test]
    fn mockup_layout_rows_and_idle_group() {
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
                            win("Weekly", UsagePeriod::Weekly, 42.0, Some(86400 * 3), now),
                        ],
                        as_of: now,
                        plan: None,
                        notes: vec![],
                    },
                ),
                status(
                    ProviderId::Kiro,
                    "Kiro",
                    1,
                    UsageState::Unavailable("kiro-cli not found".into()),
                ),
                status(ProviderId::Codex, "Codex", 0, UsageState::Unavailable("x".into())),
                status(ProviderId::Gemini, "Gemini CLI", 0, UsageState::Unavailable("x".into())),
            ],
            metrics: SelfMetrics {
                memory_bytes: 22 * 1024 * 1024,
                cpu_percent: 0.4,
            },
            taken_at: now,
            scan_duration: Duration::ZERO,
        };
        let vm = ViewModel::build(&snap, &Settings::default(), now, 0);
        assert_eq!(vm.active_total, 3);
        assert_eq!(vm.rows.len(), 2);
        let claude = &vm.rows[0];
        assert_eq!((claude.headline.as_str(), claude.caption.as_str()), ("68%", "5h limit"));
        assert_eq!(claude.status, RowStatus::Running(2));
        assert_eq!(claude.bars.len(), 2);
        assert_eq!(claude.bars[1].label, "Weekly usage");
        assert!(claude.note.as_deref().unwrap().contains("5h resets in 2h 14m"));
        let kiro = &vm.rows[1];
        assert_eq!((kiro.headline.as_str(), kiro.caption.as_str()), ("—", "Unavailable"));
        assert_eq!(vm.idle_group.as_ref().unwrap().names, "Codex · Gemini CLI");
        assert_eq!(vm.compact.percentage.as_deref(), Some("68%"));
        assert_eq!(vm.memory, "22 MB");
        assert!(vm.tooltip.contains("Claude: 2 sessions; 5-hour 68% (resets in 2h 14m)"));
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
    fn tools_not_on_this_machine_are_hidden() {
        let now = SystemTime::now();
        let mut kiro = status(ProviderId::Kiro, "Kiro", 0, UsageState::Unavailable("x".into()));
        kiro.installed = false;
        let mut gemini = status(ProviderId::Gemini, "Gemini CLI", 0, UsageState::Unavailable("x".into()));
        gemini.installed = false;
        let mut claude = status(ProviderId::Claude, "Claude", 0, UsageState::Unavailable("n".into()));
        claude.setup = Some(SetupAction::ConnectClaude);
        let snap = Snapshot::empty(vec![
            claude,
            kiro,
            status(ProviderId::Codex, "Codex", 0, UsageState::Unavailable("x".into())),
            gemini,
        ]);
        let vm = ViewModel::build(&snap, &Settings::default(), now, 0);
        assert_eq!(vm.rows.iter().map(|r| r.id).collect::<Vec<_>>(), [ProviderId::Claude]);
        assert_eq!(vm.rows[0].setup, Some(SetupAction::ConnectClaude));
        assert_eq!(vm.idle_group.as_ref().unwrap().ids, [ProviderId::Codex]);
    }

    #[test]
    fn view_model_is_stable_for_equal_input() {
        let now = SystemTime::now();
        let snap = Snapshot::empty(vec![status(ProviderId::Claude, "Claude", 0, UsageState::NotChecked)]);
        let a = ViewModel::build(&snap, &Settings::default(), now, 0);
        let b = ViewModel::build(&snap, &Settings::default(), now + Duration::from_secs(1), 0);
        assert_eq!(a, b, "no redraw needed when nothing visible changed");
    }
}
