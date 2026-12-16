//! Converts the statusline bridge record into normalized usage.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::statusline::{BridgeRecord, RateWindow};
use crate::core::state::{UsagePeriod, UsageSource, UsageState, UsageWindow};

pub const NOT_CONNECTED: &str = "Not connected. Click Connect.";
/// Connected, but Claude Code has not run the bridge since. A Claude Code that
/// was already open must be restarted to read the new status line.
pub const NEVER_RAN: &str =
    "Claude Code has not run the bridge yet. Send a message; restart Claude Code if this stays.";
/// The bridge ran, but Claude Code sent no `rate_limits`. Its docs: they are sent
/// only to claude.ai Pro, Max and Ultra sign-ins, after the first reply.
pub const NO_LIMITS: &str = "No plan limits from Claude Code. They need a claude.ai Pro/Max sign-in.";

/// Why a connected bridge has no usage yet, from its heartbeat record.
pub fn waiting_reason(beat: Option<&super::statusline::SeenRecord>) -> &'static str {
    match beat {
        None => NEVER_RAN,
        Some(_) => NO_LIMITS,
    }
}

fn at(secs: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs.max(0) as u64)
}

fn window(label: &'static str, period: UsagePeriod, w: &RateWindow) -> UsageWindow {
    UsageWindow {
        label,
        period,
        used: None,
        limit: None,
        percentage: w.used_percentage.max(0.0),
        resets_at: w.resets_at.map(at),
        reset_label: None,
        source: UsageSource::ClaudeStatusLine,
    }
}

/// Normalizes a bridge record. Windows whose reset time has passed are dropped,
/// because their percentage describes a period that is over. Claude Code does
/// the same.
pub fn normalize(record: &BridgeRecord, now: SystemTime) -> UsageState {
    let l = &record.rate_limits;
    let mut windows = Vec::new();
    if let Some(w) = &l.five_hour {
        windows.push(window("5-hour", UsagePeriod::FiveHours, w));
    }
    if let Some(w) = &l.seven_day {
        windows.push(window("Weekly", UsagePeriod::Weekly, w));
    }
    if let Some(s) = &l.spend_limit {
        let period = match s.period.as_deref() {
            Some("daily") => UsagePeriod::Daily,
            Some("weekly") => UsagePeriod::Weekly,
            Some("monthly") => UsagePeriod::Monthly,
            _ => UsagePeriod::Other,
        };
        windows.push(UsageWindow {
            label: "Spend",
            period,
            used: s.used_usd,
            limit: s.limit_usd,
            percentage: s.used_percentage.max(0.0),
            resets_at: s.resets_at.map(at),
            reset_label: None,
            source: UsageSource::ClaudeStatusLine,
        });
    }
    let had_any = !windows.is_empty();
    windows.retain(|w| !w.is_expired(now));
    if windows.is_empty() {
        return UsageState::Unavailable(if had_any {
            "Limit window reset. Waiting for Claude Code activity".into()
        } else {
            "No rate-limit data from Claude Code yet".into()
        });
    }
    let mut notes = Vec::new();
    if let Some(v) = &record.claude_version {
        notes.push(format!("Claude Code {v}"));
    }
    UsageState::Available {
        windows,
        as_of: at(record.updated_at),
        plan: None,
        notes,
    }
}

/// Reads and normalizes the bridge file.
pub fn read(path: &std::path::Path, now: SystemTime) -> UsageState {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<BridgeRecord>(&bytes) {
            Ok(record) => normalize(&record, now),
            Err(_) => UsageState::Unavailable("Claude usage file is unreadable".into()),
        },
        Err(_) => UsageState::Unavailable(NOT_CONNECTED.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::claude::statusline::{RateLimits, SpendLimit};

    fn rec(five: Option<(f64, i64)>, week: Option<(f64, i64)>) -> BridgeRecord {
        let w = |(p, r)| RateWindow {
            used_percentage: p,
            resets_at: Some(r),
        };
        BridgeRecord {
            format: 1,
            updated_at: 1000,
            claude_version: Some("2.1.90".into()),
            rate_limits: RateLimits {
                five_hour: five.map(w),
                seven_day: week.map(w),
                spend_limit: None,
            },
        }
    }

    #[test]
    fn normalizes_both_windows_in_order() {
        let s = normalize(&rec(Some((68.0, 5000)), Some((42.0, 90000))), at(2000));
        let w = s.windows();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].label, w[0].percentage), ("5-hour", 68.0));
        assert_eq!((w[1].label, w[1].percentage), ("Weekly", 42.0));
        assert_eq!(w[0].resets_at, Some(at(5000)));
        assert!(matches!(s, UsageState::Available { as_of, .. } if as_of == at(1000)));
    }

    #[test]
    fn expired_windows_are_dropped_never_guessed() {
        let s = normalize(&rec(Some((90.0, 1500)), Some((42.0, 90000))), at(2000));
        assert_eq!(s.windows().len(), 1);
        assert_eq!(s.windows()[0].label, "Weekly");

        let s = normalize(&rec(Some((90.0, 1500)), None), at(2000));
        assert!(matches!(s, UsageState::Unavailable(ref m) if m.contains("reset")));
    }

    #[test]
    fn spend_limit_keeps_dollars() {
        let mut r = rec(None, None);
        r.rate_limits.spend_limit = Some(SpendLimit {
            used_percentage: 62.8,
            resets_at: Some(10_000),
            used_usd: Some(314.12),
            limit_usd: Some(500.0),
            period: Some("monthly".into()),
        });
        let s = normalize(&r, at(2000));
        let w = &s.windows()[0];
        assert_eq!(
            (w.used, w.limit, w.period),
            (Some(314.12), Some(500.0), UsagePeriod::Monthly)
        );
    }

    #[test]
    fn missing_file_is_unavailable() {
        let s = read(std::path::Path::new("/definitely/not/here.json"), SystemTime::now());
        assert_eq!(s, UsageState::Unavailable(NOT_CONNECTED.into()));
    }

    #[test]
    fn waiting_reason_tells_never_ran_from_no_limits() {
        use crate::providers::claude::statusline::SeenRecord;
        assert_eq!(waiting_reason(None), NEVER_RAN);
        let beat = SeenRecord {
            at: 1,
            version: Some("2.1.0".into()),
            rate_limits: false,
        };
        assert_eq!(waiting_reason(Some(&beat)), NO_LIMITS);
    }
}
