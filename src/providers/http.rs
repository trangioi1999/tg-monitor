//! HTTPS GET for account usage endpoints, run on a background thread so the
//! worker never blocks.
//!
//! Tokens are passed in a header and never logged; response bodies are not
//! logged either (only their top-level key names, for diagnosing format changes).

use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Outcome of one request: HTTP status and body, or a transport error.
pub type Response = Result<(u16, String), String>;

const TIMEOUT: Duration = Duration::from_secs(20);

/// Work running on its own thread, polled to completion.
pub struct Job<T> {
    handle: Option<JoinHandle<T>>,
}

/// One GET running on its own thread.
pub type HttpJob = Job<Response>;

impl<T: Send + 'static> Job<T> {
    pub fn spawn(f: impl FnOnce() -> T + Send + 'static) -> Job<T> {
        let handle = std::thread::Builder::new().name("usage-fetch".into()).spawn(f).ok();
        Job { handle }
    }

    /// `None` while the work runs; `Some(None)` if the thread could not run.
    pub fn poll_raw(&mut self) -> Option<Option<T>> {
        match &self.handle {
            Some(h) if !h.is_finished() => None,
            _ => Some(self.handle.take().and_then(|h| h.join().ok())),
        }
    }
}

impl Job<Response> {
    pub fn get(url: String, headers: Vec<(&'static str, String)>) -> HttpJob {
        Job::spawn(move || get_blocking(&url, &headers))
    }

    /// `None` while the request is in flight.
    pub fn poll(&mut self) -> Option<Response> {
        self.poll_raw()
            .map(|r| r.unwrap_or_else(|| Err("request thread failed".into())))
    }
}

/// POST of a JSON body to a server on this machine (`127.0.0.1`) only. Such
/// local servers use self-signed certificates, so the certificate is not
/// checked here; no proxy, no redirects (a redirect could carry headers away).
#[cfg(any(windows, target_os = "macos"))]
pub fn post_local(port: u16, https: bool, path: &str, headers: &[(&'static str, String)], body: &str) -> Response {
    let scheme = if https { "https" } else { "http" };
    let url = format!("{scheme}://127.0.0.1:{port}{path}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(3)))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .disable_verification(true)
                .build(),
        )
        .build()
        .into();
    let mut req = agent.post(&url).header("Content-Type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    match req.send(body) {
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let body = resp
                .body_mut()
                .with_config()
                .limit(4 << 20)
                .read_to_string()
                .map_err(|e| e.to_string())?;
            Ok((status, body))
        }
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn post_local(_port: u16, _https: bool, _path: &str, _headers: &[(&'static str, String)], _body: &str) -> Response {
    Err("not supported on this platform".into())
}

#[cfg(any(windows, target_os = "macos"))]
fn get_blocking(url: &str, headers: &[(&'static str, String)]) -> Response {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let mut req = agent.get(url);
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    match req.call() {
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let body = resp
                .body_mut()
                .with_config()
                .limit(1 << 20)
                .read_to_string()
                .map_err(|e| e.to_string())?;
            Ok((status, body))
        }
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn get_blocking(_url: &str, _headers: &[(&'static str, String)]) -> Response {
    let _ = TIMEOUT;
    Err("not supported on this platform".into())
}

/// Top-level key names of a JSON object, for logs.
pub fn keys_of(body: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(body) {
        Ok(serde_json::Value::Object(m)) => m.keys().cloned().collect::<Vec<_>>().join(","),
        _ => "(not a JSON object)".into(),
    }
}

/// Parses an RFC 3339 time (`2026-01-02T03:04:05.678Z`, `...+07:00`).
pub fn parse_rfc3339(s: &str) -> Option<SystemTime> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        let n = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
        rest = &r[n..];
    }
    let offset = match rest {
        "Z" | "z" | "" => 0,
        _ => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let oh = rest.get(1..3)?.parse::<i64>().ok()?;
            let om = rest.get(rest.len() - 2..)?.parse::<i64>().ok()?;
            sign * (oh * 3600 + om * 60)
        }
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + sec - offset;
    (secs >= 0).then(|| UNIX_EPOCH + Duration::from_secs(secs as u64))
}

/// A time given as RFC 3339 text, or as epoch seconds (or milliseconds).
pub fn parse_time(v: &serde_json::Value) -> Option<SystemTime> {
    match v {
        serde_json::Value::String(s) => parse_rfc3339(s),
        serde_json::Value::Number(n) => {
            let x = n.as_f64()?;
            if !(x.is_finite() && x > 0.0) {
                return None;
            }
            let secs = if x > 1e12 { x / 1000.0 } else { x };
            Some(UNIX_EPOCH + Duration::from_secs_f64(secs))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(t: SystemTime) -> u64 {
        t.duration_since(UNIX_EPOCH).unwrap().as_secs()
    }

    #[test]
    fn rfc3339() {
        assert_eq!(secs(parse_rfc3339("1970-01-01T00:00:00Z").unwrap()), 0);
        assert_eq!(secs(parse_rfc3339("2025-02-01T16:40:00Z").unwrap()), 1738428000);
        assert_eq!(
            secs(parse_rfc3339("2025-02-01T23:40:00.123456+07:00").unwrap()),
            1738428000
        );
        assert_eq!(secs(parse_rfc3339("2024-02-29T12:00:00-01:30").unwrap()), 1709213400);
        assert!(parse_rfc3339("yesterday").is_none());
    }

    #[test]
    fn epoch_numbers() {
        assert_eq!(secs(parse_time(&serde_json::json!(1738428000)).unwrap()), 1738428000);
        assert_eq!(
            secs(parse_time(&serde_json::json!(1738428000000u64)).unwrap()),
            1738428000
        );
    }
}
