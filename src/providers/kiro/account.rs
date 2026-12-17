//! Kiro account usage limits, as Kiro's own account dashboard shows them.
//!
//! The user asked for usage per account, whether Kiro is used from the IDE, an
//! extension or the CLI, so this reuses Kiro's existing sign-in on this machine:
//! - the access token is read from Kiro's token cache
//!   (`~/.aws/sso/cache/kiro-auth-token.json`) each time, and is never stored,
//!   logged, refreshed or written back: the sign-in stays Kiro's;
//! - it is sent only to Kiro's own AWS endpoint (`q.<region>.amazonaws.com`,
//!   region from the sign-in's profile ARN);
//! - an expired token is reported, not renewed. Kiro renews it on its next use.
//!
//! A Kiro API key (`KIRO_API_KEY`, as Kiro CLI's headless mode reads it) is used
//! instead when one is set: it is read from the environment each time, sent only
//! to the same Kiro endpoint, and never stored or logged.
//!
//! The endpoint is not a documented public API. An answer without a usable
//! used/limit pair is reported as Unavailable, never guessed.

use std::path::PathBuf;
use std::time::SystemTime;

use serde_json::Value;

use crate::core::state::{UsagePeriod, UsageSource, UsageState, UsageWindow};
use crate::providers::http::{self, HttpJob};

pub const NO_SIGN_IN: &str = "Not signed in to Kiro on this machine.";
pub const EXPIRED: &str = "Kiro sign-in expired. Open Kiro once to renew it.";

pub struct Token {
    access: String,
    expires_at: Option<SystemTime>,
    profile_arn: Option<String>,
}

fn token_file() -> Option<PathBuf> {
    crate::platform::home_dir().map(|h| h.join(".aws").join("sso").join("cache").join("kiro-auth-token.json"))
}

pub fn token_from_json(text: &str) -> Option<Token> {
    let v: Value = serde_json::from_str(text).ok()?;
    let access = v.get("accessToken")?.as_str()?.to_owned();
    if access.is_empty() {
        return None;
    }
    Some(Token {
        access,
        expires_at: v.get("expiresAt").and_then(http::parse_time),
        profile_arn: v
            .get("profileArn")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    })
}

/// The variable Kiro CLI reads its API key from.
pub const KEY_VAR: &str = "KIRO_API_KEY";

/// The Kiro API key from this app's environment, or, on Windows, from the user's
/// saved environment (a key set with `setx` after the app started).
pub fn api_key() -> Option<String> {
    key_from(std::env::var(KEY_VAR).ok(), || {
        crate::platform::system::user_env(KEY_VAR)
    })
}

fn key_from(env: Option<String>, saved: impl FnOnce() -> Option<String>) -> Option<String> {
    let clean = |v: String| Some(v.trim().to_owned()).filter(|v| !v.is_empty());
    env.and_then(clean).or_else(|| saved().and_then(clean))
}

/// Usage request authorised by a Kiro API key. Kiro tells keys from sign-in
/// tokens by the `tokentype` header; a key has no profile ARN.
pub fn start_with_key(key: &str) -> HttpJob {
    let headers = vec![
        ("Authorization".to_owned(), format!("Bearer {key}")),
        ("tokentype".to_owned(), "API_KEY".to_owned()),
        ("Accept".to_owned(), "application/json".to_owned()),
        (
            "User-Agent".to_owned(),
            format!("tg-monitor/{}", env!("CARGO_PKG_VERSION")),
        ),
    ];
    HttpJob::get(usage_url(None), headers)
}

/// The answer to `start_with_key`. A refusal names the key, not a sign-in.
pub fn finish_with_key(resp: http::Response, now: SystemTime) -> UsageState {
    match resp {
        Ok((200, body)) => match parse(&body, now) {
            UsageState::Available {
                windows, as_of, plan, ..
            } => UsageState::Available {
                windows,
                as_of,
                plan,
                notes: vec!["From your Kiro account (KIRO_API_KEY)".into()],
            },
            other => other,
        },
        Ok((code @ (401 | 403), _)) => {
            UsageState::Unavailable(format!("Kiro did not accept KIRO_API_KEY for usage (HTTP {code})."))
        }
        other => finish(other, now),
    }
}

pub fn has_sign_in() -> bool {
    token_file().is_some_and(|p| p.is_file())
}

/// `arn:aws:codewhisperer:<region>:<account>:profile/<id>` → region.
fn region_of(arn: &str) -> Option<&str> {
    let region = arn.split(':').nth(3)?;
    (!region.is_empty() && region.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some(region)
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn usage_url(profile_arn: Option<&str>) -> String {
    let region = profile_arn.and_then(region_of).unwrap_or("us-east-1");
    let mut url =
        format!("https://q.{region}.amazonaws.com/getUsageLimits?origin=AI_EDITOR&resourceType=AGENTIC_REQUEST");
    if let Some(arn) = profile_arn {
        url.push_str("&profileArn=");
        url.push_str(&encode(arn));
    }
    url
}

pub fn start(now: SystemTime) -> Result<HttpJob, UsageState> {
    let Some(token) = token_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| token_from_json(&t))
    else {
        return Err(UsageState::Unavailable(NO_SIGN_IN.into()));
    };
    if token.expires_at.is_some_and(|t| t <= now) {
        return Err(UsageState::Unavailable(EXPIRED.into()));
    }
    let headers = vec![
        ("Authorization", format!("Bearer {}", token.access)),
        ("Accept", "application/json".to_owned()),
        ("User-Agent", format!("tg-monitor/{}", env!("CARGO_PKG_VERSION"))),
    ];
    let headers = headers.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    Ok(HttpJob::get(usage_url(token.profile_arn.as_deref()), headers))
}

pub fn finish(resp: http::Response, now: SystemTime) -> UsageState {
    match resp {
        Ok((200, body)) => parse(&body, now),
        Ok((401, _)) => UsageState::Unavailable(EXPIRED.into()),
        Ok((403, body)) => {
            if body.contains("expired") || body.contains("Expired") {
                UsageState::Unavailable(EXPIRED.into())
            } else {
                UsageState::Unavailable("Kiro refused the usage request (HTTP 403).".into())
            }
        }
        Ok((code, _)) => UsageState::Unavailable(format!("Kiro usage request failed (HTTP {code}).")),
        Err(e) => UsageState::Unavailable(format!("Cannot reach Kiro: {}", e.chars().take(80).collect::<String>())),
    }
}

fn num(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| v.get(*k)?.as_f64()).filter(|x| x.is_finite())
}

const USED: &[&str] = &["currentUsageWithPrecision", "currentUsage"];
const LIMIT: &[&str] = &["usageLimitWithPrecision", "usageLimit"];

pub fn parse(body: &str, now: SystemTime) -> UsageState {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return UsageState::Unavailable("Kiro usage answer is not JSON.".into());
    };
    let resets_at = v.get("nextDateReset").and_then(http::parse_time);
    let plan = v
        .get("subscriptionInfo")
        .and_then(|s| s.get("subscriptionTitle"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut windows = Vec::new();
    for b in v
        .get("usageBreakdownList")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(used), Some(limit)) = (num(b, USED), num(b, LIMIT))
            && let Some(pct) = UsageWindow::percentage_of(used, limit)
        {
            windows.push(UsageWindow {
                label: "Credits",
                period: UsagePeriod::Monthly,
                used: Some(used),
                limit: Some(limit),
                percentage: pct,
                resets_at: b.get("nextDateReset").and_then(http::parse_time).or(resets_at),
                reset_label: None,
                source: UsageSource::KiroAccount,
            });
        }
        if let Some(t) = b
            .get("freeTrialInfo")
            .filter(|t| t.get("freeTrialStatus").and_then(Value::as_str) == Some("ACTIVE"))
            && let (Some(used), Some(limit)) = (num(t, USED), num(t, LIMIT))
            && let Some(pct) = UsageWindow::percentage_of(used, limit)
        {
            windows.push(UsageWindow {
                label: "Trial",
                period: UsagePeriod::Other,
                used: Some(used),
                limit: Some(limit),
                percentage: pct,
                resets_at: t.get("freeTrialExpiry").and_then(http::parse_time),
                reset_label: None,
                source: UsageSource::KiroAccount,
            });
        }
        for bonus in b.get("bonuses").and_then(Value::as_array).into_iter().flatten() {
            if bonus.get("status").and_then(Value::as_str) == Some("EXHAUSTED") {
                continue;
            }
            if let (Some(used), Some(limit)) = (num(bonus, USED), num(bonus, LIMIT))
                && let Some(pct) = UsageWindow::percentage_of(used, limit)
            {
                windows.push(UsageWindow {
                    label: "Bonus",
                    period: UsagePeriod::Other,
                    used: Some(used),
                    limit: Some(limit),
                    percentage: pct,
                    resets_at: bonus.get("expiresAt").and_then(http::parse_time),
                    reset_label: None,
                    source: UsageSource::KiroAccount,
                });
            }
        }
    }
    windows.retain(|w| !w.is_expired(now));
    if windows.is_empty() {
        tracing::warn!(
            "Kiro usage answer has no used/limit pair; keys: {}",
            http::keys_of(body)
        );
        return UsageState::Unavailable("Kiro usage answer has no credits I recognise.".into());
    }
    UsageState::Available {
        windows,
        as_of: now,
        plan,
        notes: vec!["From your Kiro account".into()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_comes_from_the_environment_then_the_saved_one() {
        assert_eq!(
            key_from(Some(" ksk_a ".into()), || Some("ksk_b".into())).as_deref(),
            Some("ksk_a")
        );
        assert_eq!(
            key_from(Some("  ".into()), || Some("ksk_b".into())).as_deref(),
            Some("ksk_b")
        );
        assert_eq!(key_from(None, || None), None);
    }

    #[test]
    fn a_refused_key_is_named() {
        let s = finish_with_key(Ok((403, "{}".into())), SystemTime::now());
        assert_eq!(
            s,
            UsageState::Unavailable("Kiro did not accept KIRO_API_KEY for usage (HTTP 403).".into())
        );
        let body = r#"{"usageBreakdownList":[{"currentUsage":5,"usageLimit":50}]}"#;
        let UsageState::Available { notes, .. } = finish_with_key(Ok((200, body.into())), SystemTime::now()) else {
            panic!("expected usage")
        };
        assert_eq!(notes, ["From your Kiro account (KIRO_API_KEY)"]);
    }

    #[test]
    fn url_uses_the_profile_region() {
        let arn = "arn:aws:codewhisperer:eu-central-1:123456789012:profile/ABC";
        let url = usage_url(Some(arn));
        assert!(url.starts_with("https://q.eu-central-1.amazonaws.com/getUsageLimits?"));
        assert!(url.ends_with("profileArn=arn%3Aaws%3Acodewhisperer%3Aeu-central-1%3A123456789012%3Aprofile%2FABC"));
        assert!(usage_url(None).starts_with("https://q.us-east-1.amazonaws.com/"));
    }

    #[test]
    fn parses_credits_trial_and_bonus() {
        let body = r#"{"subscriptionInfo":{"subscriptionTitle":"KIRO PRO"},"nextDateReset":4102444800,
          "usageBreakdownList":[{"displayName":"Credits","currentUsageWithPrecision":250.5,"usageLimitWithPrecision":1000,
            "freeTrialInfo":{"freeTrialStatus":"EXPIRED","currentUsageWithPrecision":1,"usageLimitWithPrecision":2},
            "bonuses":[{"bonusCode":"X","currentUsage":10,"usageLimit":100,"status":"ACTIVE"},
                       {"bonusCode":"Y","currentUsage":50,"usageLimit":50,"status":"EXHAUSTED"}]}]}"#;
        let UsageState::Available { windows, plan, .. } = parse(body, SystemTime::now()) else {
            panic!("expected usage")
        };
        assert_eq!(plan.as_deref(), Some("KIRO PRO"));
        assert_eq!(windows.len(), 2);
        assert!((windows[0].percentage - 25.05).abs() < 1e-9);
        assert!(windows[0].resets_at.is_some());
        assert_eq!(windows[1].label, "Bonus");
    }

    #[test]
    fn missing_limits_are_unavailable() {
        assert!(matches!(
            parse(r#"{"usageBreakdownList":[{"currentUsage":3}]}"#, SystemTime::now()),
            UsageState::Unavailable(_)
        ));
        let t = token_from_json(r#"{"accessToken":"a","expiresAt":"2099-01-01T00:00:00.000Z","profileArn":"arn:aws:codewhisperer:us-east-1:1:profile/x"}"#).unwrap();
        assert!(t.expires_at.is_some() && t.profile_arn.is_some());
    }
}
