//! Claude account usage, as Claude Code's own `/usage` shows it.
//!
//! The user asked for usage per account rather than per CLI session, so this
//! reuses the sign-in Claude Code already has on this machine:
//! - the access token is read from Claude Code's credential store
//!   (`~/.claude/.credentials.json`, or the macOS Keychain item
//!   `Claude Code-credentials`) each time, and is never stored, logged, refreshed
//!   or written back: the sign-in stays Claude Code's;
//! - it is sent only where Claude Code itself sends it: `api.anthropic.com`, or
//!   the gateway Claude Code is set to use (`ANTHROPIC_BASE_URL`, with its
//!   `ANTHROPIC_CUSTOM_HEADERS`, from Claude Code's `settings.json` `env` or this
//!   process's environment; https only);
//! - an expired token is reported, not renewed. Claude Code renews it on its next use.
//!
//! The endpoint is not a documented public API. Anything it returns that is not
//! a recognisable percentage is reported as Unavailable, never guessed.

use std::path::PathBuf;
use std::time::SystemTime;

use serde_json::Value;

use crate::core::state::{UsagePeriod, UsageSource, UsageState, UsageWindow};
use crate::providers::http::{self, HttpJob};

pub const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const OAUTH_BETA: &str = "oauth-2025-04-20";

/// Why there is no account usage, worded for the widget.
pub const NO_SIGN_IN: &str = "Not signed in to Claude Code with a claude.ai account.";
pub const BLOCKED: &str = "Your network blocks the usage request (a firewall answered instead).";
pub const EXPIRED: &str = "Claude sign-in expired. Open Claude Code once to renew it.";

/// What the credential store holds, as far as this module needs it.
pub struct Token {
    access: String,
    expires_at: Option<SystemTime>,
}

fn credentials_file() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join(".credentials.json"));
    }
    crate::platform::home_dir().map(|h| h.join(".claude").join(".credentials.json"))
}

/// Parses Claude Code's credential JSON (`{"claudeAiOauth": {...}}`).
pub fn token_from_json(text: &str) -> Option<Token> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.get("claudeAiOauth")?;
    let access = o.get("accessToken")?.as_str()?.to_owned();
    if access.is_empty() {
        return None;
    }
    let expires_at = o.get("expiresAt").and_then(http::parse_time);
    Some(Token { access, expires_at })
}

/// macOS keeps Claude Code's credentials in the login Keychain. `security`
/// prints the item on stdout (a pipe of ours), so the token never appears in
/// a command line. macOS may ask the user once to allow it.
#[cfg(target_os = "macos")]
fn keychain_token() -> Option<Token> {
    let out = std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "Claude Code-credentials", "-w"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    token_from_json(String::from_utf8_lossy(&out.stdout).trim())
}

#[cfg(not(target_os = "macos"))]
fn keychain_token() -> Option<Token> {
    None
}

pub fn read_token() -> Option<Token> {
    credentials_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| token_from_json(&t))
        .or_else(keychain_token)
}

/// Starts a request, or says why none can be made.
/// Claude Code version used when the installed one is not known.
const FALLBACK_VERSION: &str = "2.1.0";

/// The endpoint answers Claude Code's own client (HTTP 503 for other names), so
/// the request names the Claude Code version installed here, as other usage
/// monitors do.
pub fn user_agent(claude_version: Option<&str>) -> String {
    let v = claude_version
        .and_then(|v| v.split_whitespace().next())
        .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        .unwrap_or(FALLBACK_VERSION);
    format!("claude-code/{v}")
}

pub fn start(now: SystemTime, claude_version: Option<&str>) -> Result<HttpJob, UsageState> {
    let Some(token) = read_token() else {
        return Err(UsageState::Unavailable(NO_SIGN_IN.into()));
    };
    if token.expires_at.is_some_and(|t| t <= now) {
        return Err(UsageState::Unavailable(EXPIRED.into()));
    }
    let route = route();
    if route.gateway {
        tracing::info!(
            "Claude usage via gateway {} ({} custom header(s))",
            host_of(&route.url),
            route.headers.len()
        );
    }
    let mut headers: Vec<(String, String)> = vec![
        ("Authorization".into(), format!("Bearer {}", token.access)),
        ("anthropic-beta".into(), OAUTH_BETA.to_owned()),
        ("Accept".into(), "application/json".to_owned()),
        ("User-Agent".into(), user_agent(claude_version)),
    ];
    headers.extend(route.headers);
    Ok(HttpJob::get(route.url, headers))
}

/// Where Claude Code sends its requests: the usage URL and any extra headers.
pub struct Route {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub gateway: bool,
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

/// A value of this process's environment (if non-empty), else Claude Code's `env` settings.
fn claude_env_with(env_val: Option<String>, settings: Option<&Value>, key: &str) -> Option<String> {
    env_val
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            settings?
                .get("env")?
                .get(key)?
                .as_str()
                .map(|s| s.trim().to_owned())
                .filter(|v| !v.is_empty())
        })
}

fn claude_env(settings: Option<&Value>, key: &str) -> Option<String> {
    claude_env_with(std::env::var(key).ok(), settings, key)
}

/// Parses Claude Code's `settings.json`, tolerating a leading UTF-8 BOM (common on Windows).
fn parse_settings_bytes(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    serde_json::from_slice(body)
}

/// `Name: value` lines, as Claude Code reads `ANTHROPIC_CUSTOM_HEADERS`.
pub fn custom_headers(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            let k = k.trim();
            let ok = !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            ok.then(|| (k.to_owned(), v.trim().to_owned()))
        })
        .collect()
}

pub fn route_from(settings: Option<&Value>) -> Route {
    let direct = Route {
        url: USAGE_URL.to_owned(),
        headers: Vec::new(),
        gateway: false,
    };
    let Some(base) = claude_env(settings, "ANTHROPIC_BASE_URL") else {
        return direct;
    };
    // Only an https gateway gets the sign-in token.
    if !base.starts_with("https://") {
        tracing::warn!("ANTHROPIC_BASE_URL is not https; usage is asked from api.anthropic.com");
        return direct;
    }
    Route {
        url: format!("{}/api/oauth/usage", base.trim_end_matches('/')),
        headers: claude_env(settings, "ANTHROPIC_CUSTOM_HEADERS")
            .map(|h| custom_headers(&h))
            .unwrap_or_default(),
        gateway: true,
    }
}

pub fn route() -> Route {
    let settings = super::connect::settings_path().and_then(|p| {
        let bytes = std::fs::read(&p).ok()?;
        match parse_settings_bytes(&bytes) {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::warn!("Cannot parse Claude settings.json ({e}); using api.anthropic.com");
                None
            }
        }
    });
    route_from(settings.as_ref())
}

/// Turns the endpoint's answer into usage.
pub fn finish(resp: http::Response, now: SystemTime) -> UsageState {
    match resp {
        Ok((200, body)) => parse(&body, now),
        // A web page instead of the API's JSON: a firewall or proxy on this
        // network answered (for example a company "Application Blocked" page).
        Ok((code, body)) if code != 200 && body.trim_start().starts_with('<') => {
            tracing::warn!("Claude usage request: HTTP {code} answered by a web page, not the API");
            UsageState::Unavailable(BLOCKED.into())
        }
        Ok((code, body)) => {
            let detail = error_message(&body);
            tracing::warn!("Claude usage request: HTTP {code} {detail}");
            let detail = if detail.is_empty() {
                String::new()
            } else {
                format!(" ({detail})")
            };
            UsageState::Unavailable(match code {
                401 => EXPIRED.into(),
                403 => format!("Claude refused the usage request (HTTP 403){detail}."),
                429 => "Claude says too many requests (HTTP 429); trying again in 10 min.".into(),
                _ => format!("Claude usage request failed (HTTP {code}){detail}."),
            })
        }
        Err(e) => {
            tracing::warn!("Claude usage request failed: {e}");
            UsageState::Unavailable(format!("Cannot reach the Claude usage server: {}", short(&e)))
        }
    }
}

/// The `error.message` of an API error answer, shortened. It says what is wrong
/// with the request (never contains the token).
fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            let e = v.get("error")?;
            e.get("message").or(Some(e))?.as_str().map(short)
        })
        .unwrap_or_default()
}

fn short(s: &str) -> String {
    s.chars().take(80).collect()
}

/// A window's used percentage (0–100). The endpoint calls it `utilization`.
fn percent_of(w: &Value) -> Option<f64> {
    ["utilization", "used_percentage", "utilization_precise"]
        .iter()
        .find_map(|k| w.get(*k)?.as_f64())
        .filter(|p| p.is_finite() && *p >= 0.0)
}

const WINDOWS: &[(&str, &str, UsagePeriod)] = &[
    ("five_hour", "5 hours", UsagePeriod::FiveHours),
    ("seven_day", "Week", UsagePeriod::Weekly),
    ("seven_day_oauth_apps", "Week", UsagePeriod::Weekly),
    ("seven_day_opus", "Opus week", UsagePeriod::Weekly),
    ("seven_day_sonnet", "Sonnet week", UsagePeriod::Weekly),
];

pub fn parse(body: &str, now: SystemTime) -> UsageState {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return UsageState::Unavailable("Claude usage answer is not JSON.".into());
    };
    let mut windows = Vec::new();
    for (key, label, period) in WINDOWS {
        let Some(w) = v.get(*key).filter(|w| w.is_object()) else {
            continue;
        };
        let Some(pct) = percent_of(w) else { continue };
        if windows.iter().any(|x: &UsageWindow| x.label == *label) {
            continue;
        }
        windows.push(UsageWindow {
            label,
            period: *period,
            used: None,
            limit: None,
            percentage: pct,
            resets_at: w.get("resets_at").and_then(http::parse_time),
            reset_label: None,
            source: UsageSource::ClaudeAccount,
        });
    }
    windows.retain(|w| !w.is_expired(now));
    if windows.is_empty() {
        tracing::warn!("Claude usage answer has no known window; keys: {}", http::keys_of(body));
        return UsageState::Unavailable("Claude usage answer has no limits I recognise.".into());
    }
    UsageState::Available {
        windows,
        as_of: now,
        plan: None,
        notes: vec!["From your Claude account".into()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_token_shape() {
        let t =
            token_from_json(r#"{"claudeAiOauth":{"accessToken":"x","expiresAt":4102444800000,"scopes":[]}}"#).unwrap();
        assert_eq!(t.access, "x");
        assert!(t.expires_at.is_some());
        assert!(token_from_json(r#"{"other":{}}"#).is_none());
    }

    #[test]
    fn parses_windows_and_skips_empty_ones() {
        let body = r#"{"five_hour":{"utilization":20.0,"resets_at":"2099-01-01T00:00:00+00:00"},
            "seven_day":{"utilization":25,"resets_at":"2099-01-05T00:00:00Z"},
            "seven_day_opus":null,"extra_usage":{"is_enabled":false}}"#;
        let UsageState::Available { windows, .. } = parse(body, SystemTime::now()) else {
            panic!("expected usage")
        };
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].percentage, 20.0);
        assert_eq!(windows[1].label, "Week");
        assert!(windows[1].resets_at.is_some());
    }

    #[test]
    fn unknown_answer_is_unavailable_not_a_guess() {
        assert!(matches!(
            parse(r#"{"x":1}"#, SystemTime::now()),
            UsageState::Unavailable(_)
        ));
        assert!(
            matches!(finish(Ok((401, String::new())), SystemTime::now()), UsageState::Unavailable(m) if m == EXPIRED)
        );
    }

    #[test]
    fn errors_carry_the_api_message() {
        let body = r#"{"type":"error","error":{"type":"rate_limit_error","message":"Rate limited"}}"#;
        let UsageState::Unavailable(m) = finish(Ok((403, body.into())), SystemTime::now()) else {
            panic!()
        };
        assert!(m.contains("Rate limited") && m.contains("403"), "{m}");
    }

    #[test]
    fn user_agent_names_claude_code() {
        assert_eq!(user_agent(Some("2.1.348 (Claude Code)")), "claude-code/2.1.348");
        assert_eq!(user_agent(None), "claude-code/2.1.0");
        assert_eq!(user_agent(Some("bad/value")), "claude-code/2.1.0");
    }

    #[test]
    fn firewall_pages_are_reported_as_blocked() {
        let page = "\n<html><head><title>Application Blocked</title></head></html>";
        assert_eq!(
            finish(Ok((503, page.into())), SystemTime::now()),
            UsageState::Unavailable(BLOCKED.into())
        );
    }

    #[test]
    fn follows_claude_codes_gateway_settings() {
        if std::env::var_os("ANTHROPIC_BASE_URL").is_some() {
            return;
        }
        let s = serde_json::json!({"env":{
            "ANTHROPIC_BASE_URL":"https://gw.example.dev/",
            "ANTHROPIC_CUSTOM_HEADERS":"X-Proxy-Token: abc\nBad Header: x\nX-Two:2"}});
        let r = route_from(Some(&s));
        assert!(r.gateway);
        assert_eq!(r.url, "https://gw.example.dev/api/oauth/usage");
        assert_eq!(
            r.headers,
            vec![
                ("X-Proxy-Token".to_owned(), "abc".to_owned()),
                ("X-Two".to_owned(), "2".to_owned())
            ]
        );
        let plain = serde_json::json!({"env":{"ANTHROPIC_BASE_URL":"http://gw.example.dev"}});
        assert_eq!(route_from(Some(&plain)).url, USAGE_URL);
        assert_eq!(route_from(None).url, USAGE_URL);
    }

    #[test]
    fn settings_utf8_bom_and_empty_env_fallback() {
        let with_bom = b"\xEF\xBB\xBF{\"env\":{\"ANTHROPIC_BASE_URL\":\"https://gw.example.dev\"}}";
        let v = parse_settings_bytes(with_bom).expect("BOM settings should parse");
        assert_eq!(
            claude_env_with(Some("   ".into()), Some(&v), "ANTHROPIC_BASE_URL").as_deref(),
            Some("https://gw.example.dev")
        );
        assert_eq!(
            claude_env_with(Some("https://override.dev".into()), Some(&v), "ANTHROPIC_BASE_URL").as_deref(),
            Some("https://override.dev")
        );
        assert_eq!(host_of("https://gw.example.dev/api/oauth/usage"), "gw.example.dev");
    }
}
