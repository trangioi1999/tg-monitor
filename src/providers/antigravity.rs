//! Antigravity provider: app session detection, plus model quota from the
//! running app's own local language server.
//!
//! While Antigravity runs, its language server (`language_server_*`) listens
//! on `127.0.0.1` and answers Connect RPC calls guarded by a per-run CSRF token
//! that it receives on its command line. The Antigravity UI reads the user's
//! quota from it the same way. So, at the user's request:
//! - the token and ports are read from that process on this machine (its
//!   command line and listening sockets), each time, and never stored or logged;
//! - requests go only to `127.0.0.1`, never off the machine;
//! - with Antigravity closed there is no quota: Unavailable, never a guess.

use std::time::SystemTime;

use serde_json::{Value, json};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::http::{self, Job};
use super::{Descriptor, InstallHints, Provider, UsageContext};
use crate::core::state::{ProviderId, UsagePeriod, UsageSource, UsageState, UsageWindow};
use crate::monitor::process::MatchRules;

pub static DESCRIPTOR: Descriptor = Descriptor {
    id: ProviderId::Antigravity,
    display_name: "Antigravity",
    rules: MatchRules {
        // The IDE (`Antigravity.exe`, `Antigravity.app/Contents/MacOS/Electron`);
        // its helpers and language server are its children, so each window counts once.
        names: &["antigravity"],
        exe_contains: &["/antigravity.app/contents/macos/"],
        script_contains: &[],
        exclude_exe_contains: &[],
    },
    install: InstallHints {
        commands: &[],
        apps: &["Antigravity"],
        home_markers: &[".antigravity", ".gemini/antigravity"],
    },
};

pub const NOT_RUNNING: &str = "Open Antigravity to see its quota.";
const SERVICE: &str = "/exa.language_server_pb.LanguageServerService/";
const MIN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);

/// The language server of a running Antigravity: its pid, CSRF token and the
/// HTTP port it was given for extensions.
#[derive(Debug, PartialEq)]
pub struct Server {
    pub pid: u32,
    pub csrf: String,
    pub extension_port: Option<u16>,
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let eq = format!("{name}=");
    args.iter().enumerate().find_map(|(i, a)| {
        a.strip_prefix(&eq)
            .or_else(|| (a == name).then(|| args.get(i + 1).map(String::as_str)).flatten())
    })
}

/// A language server process of Antigravity, from its name, path and arguments.
pub fn server_from(pid: u32, name: &str, exe: &str, args: &[String]) -> Option<Server> {
    let name = name.to_ascii_lowercase();
    let exe = exe.to_ascii_lowercase().replace('\\', "/");
    if !name.starts_with("language_server") || !exe.contains("antigravity") {
        return None;
    }
    let csrf = flag(args, "--csrf_token").filter(|t| !t.is_empty() && t.len() < 512)?;
    Some(Server {
        pid,
        csrf: csrf.to_owned(),
        extension_port: flag(args, "--extension_server_port").and_then(|p| p.parse().ok()),
    })
}

fn find_servers() -> Vec<Server> {
    let Ok(mut sys) = System::new() else {
        return Vec::new();
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    sys.processes()
        .iter()
        .filter_map(|(pid, p)| {
            let name = p.name().to_string_lossy();
            if !name.to_ascii_lowercase().starts_with("language_server") {
                return None;
            }
            let exe = p.exe().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
            let args: Vec<String> = p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect();
            server_from(pid.as_u32(), &name, &exe, &args)
        })
        .collect()
}

fn rpc(port: u16, https: bool, csrf: &str, method: &str, body: &Value) -> Option<Value> {
    let headers = [
        ("X-Codeium-Csrf-Token", csrf.to_owned()),
        ("Connect-Protocol-Version", "1".to_owned()),
    ];
    match http::post_local(port, https, &format!("{SERVICE}{method}"), &headers, &body.to_string()) {
        Ok((200, text)) => serde_json::from_str(&text).ok(),
        _ => None,
    }
}

fn metadata() -> Value {
    json!({"metadata": {"ideName": "antigravity", "extensionName": "antigravity", "locale": "en"}})
}

/// Asks one running Antigravity for its quota. Blocking; run on a job thread.
fn fetch(now: SystemTime) -> UsageState {
    let servers = find_servers();
    if servers.is_empty() {
        return UsageState::Unavailable(NOT_RUNNING.into());
    }
    for s in &servers {
        // The extension port speaks plain HTTP; the other listening ports HTTPS.
        let mut targets: Vec<(u16, bool)> = s.extension_port.map(|p| (p, false)).into_iter().collect();
        for p in crate::platform::process::listening_ports(s.pid) {
            if Some(p) != s.extension_port {
                targets.push((p, true));
                targets.push((p, false));
            }
        }
        for (port, https) in targets {
            if let Some(v) = rpc(port, https, &s.csrf, "RetrieveUserQuotaSummary", &metadata())
                && let Some(state) = parse_summary(&v, now)
            {
                return state;
            }
            if let Some(v) = rpc(port, https, &s.csrf, "GetUserStatus", &metadata()) {
                return parse_status(&v, now);
            }
        }
    }
    UsageState::Unavailable("Antigravity is running but did not answer.".into())
}

fn used_from_remaining(v: Option<&Value>) -> Option<f64> {
    let f = v?.as_f64()?;
    (0.0..=1.0).contains(&f).then_some((1.0 - f) * 100.0)
}

fn bucket_label(id: &str) -> &'static str {
    match id {
        "gemini-session" => "Session",
        "gemini-weekly" => "Week",
        "3p-session" => "Claude session",
        "3p-weekly" => "Claude week",
        _ => "Quota",
    }
}

/// `RetrieveUserQuotaSummary`: groups of buckets with `remainingFraction`.
pub fn parse_summary(v: &Value, now: SystemTime) -> Option<UsageState> {
    let groups = v.get("groups").or_else(|| v.pointer("/response/groups"))?.as_array()?;
    let mut windows = Vec::new();
    for b in groups.iter().filter_map(|g| g.get("buckets")?.as_array()).flatten() {
        if b.get("disabled").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let id = b.get("bucketId").and_then(Value::as_str).unwrap_or("");
        let Some(pct) = used_from_remaining(b.get("remainingFraction")) else {
            continue;
        };
        windows.push(UsageWindow {
            label: bucket_label(id),
            period: if id.ends_with("weekly") {
                UsagePeriod::Weekly
            } else {
                UsagePeriod::Other
            },
            used: None,
            limit: None,
            percentage: pct,
            resets_at: b.get("resetTime").and_then(http::parse_time),
            reset_label: None,
            source: UsageSource::AntigravityLocal,
        });
    }
    windows.retain(|w| !w.is_expired(now));
    (!windows.is_empty()).then(|| available(windows, plan_of(v), now))
}

fn plan_of(v: &Value) -> Option<String> {
    let s = v.get("userStatus").unwrap_or(v);
    s.pointer("/userTier/name")
        .or_else(|| s.pointer("/planStatus/planInfo/planName"))
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
        .map(str::to_owned)
}

/// `GetUserStatus`: per-model `quotaInfo`. The models most used are shown.
pub fn parse_status(v: &Value, now: SystemTime) -> UsageState {
    let models = v
        .pointer("/userStatus/cascadeModelConfigData/clientModelConfigs")
        .and_then(Value::as_array);
    let mut windows: Vec<UsageWindow> = models
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let q = m.get("quotaInfo")?;
            Some(UsageWindow {
                label: model_family(m.get("label").and_then(Value::as_str).unwrap_or("")),
                period: UsagePeriod::Other,
                used: None,
                limit: None,
                percentage: used_from_remaining(q.get("remainingFraction"))?,
                resets_at: q.get("resetTime").and_then(http::parse_time),
                reset_label: None,
                source: UsageSource::AntigravityLocal,
            })
        })
        .collect();
    windows.retain(|w| !w.is_expired(now));
    // One line per model family: the most used model of it.
    windows.sort_by(|a, b| b.percentage.total_cmp(&a.percentage));
    let mut seen = Vec::new();
    windows.retain(|w| {
        let first = !seen.contains(&w.label);
        seen.push(w.label);
        first
    });
    windows.truncate(3);
    if windows.is_empty() {
        tracing::warn!(
            "Antigravity status has no model quota; keys: {}",
            http::keys_of(&v.to_string())
        );
        return UsageState::Unavailable("Antigravity sent no quota.".into());
    }
    available(windows, plan_of(v), now)
}

/// A model's family, as a short meter label.
fn model_family(label: &str) -> &'static str {
    let l = label.to_ascii_lowercase();
    if l.contains("claude") {
        "Claude"
    } else if l.contains("flash") {
        "Flash"
    } else if l.contains("gemini") {
        "Gemini"
    } else if l.contains("gpt") {
        "GPT"
    } else {
        "Model"
    }
}

fn available(windows: Vec<UsageWindow>, plan: Option<String>, now: SystemTime) -> UsageState {
    UsageState::Available {
        windows,
        as_of: now,
        plan,
        notes: vec!["From the running Antigravity app".into()],
    }
}

pub struct AntigravityProvider {
    job: Option<Job<UsageState>>,
    next_due: std::time::Instant,
    last: Option<UsageState>,
}

impl Default for AntigravityProvider {
    fn default() -> Self {
        AntigravityProvider {
            job: None,
            next_due: std::time::Instant::now(),
            last: None,
        }
    }
}

impl Provider for AntigravityProvider {
    fn descriptor(&self) -> &'static Descriptor {
        &DESCRIPTOR
    }

    fn poll_usage(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState> {
        if let Some(job) = self.job.as_mut() {
            let state = job
                .poll_raw()?
                .unwrap_or_else(|| UsageState::Unavailable("Antigravity check failed.".into()));
            self.job = None;
            if self.last.as_ref() == Some(&state) {
                return None;
            }
            self.last = Some(state.clone());
            return Some(state);
        }
        let now = std::time::Instant::now();
        if now < self.next_due {
            return None;
        }
        // Not running: look again soon, so the quota shows once it opens.
        self.next_due = now
            + if ctx.running {
                ctx.refresh_interval.max(MIN_INTERVAL)
            } else {
                MIN_INTERVAL
            };
        let t = ctx.now;
        self.job = Some(Job::spawn(move || fetch(t)));
        None
    }

    fn request_refresh(&mut self) {
        if self.job.is_none() {
            self.next_due = std::time::Instant::now();
        }
    }

    fn is_busy(&self) -> bool {
        self.job.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn finds_the_language_server_and_its_flags() {
        let exe = r"C:\Users\u\AppData\Local\Programs\Antigravity\resources\app\extensions\antigravity\bin\language_server_windows_x64.exe";
        let s = server_from(
            7,
            "language_server_windows_x64.exe",
            exe,
            &args("x --csrf_token abc-123 --extension_server_port=51234 --other"),
        )
        .unwrap();
        assert_eq!(s.csrf, "abc-123");
        assert_eq!(s.extension_port, Some(51234));
        // Another product's language server, or no token: not ours.
        assert!(
            server_from(
                8,
                "language_server",
                "/opt/windsurf/bin/language_server",
                &args("--csrf_token x")
            )
            .is_none()
        );
        assert!(
            server_from(
                9,
                "language_server_macos_arm",
                "/Applications/Antigravity.app/x",
                &args("--csrf_token")
            )
            .is_none()
        );
    }

    #[test]
    fn summary_buckets_become_used_percentages() {
        let v = json!({"groups":[{"buckets":[
            {"bucketId":"gemini-weekly","remainingFraction":0.75,"resetTime":"2099-01-01T00:00:00Z"},
            {"bucketId":"3p-session","remainingFraction":0.1},
            {"bucketId":"gemini-session","remainingFraction":1.5},
            {"bucketId":"x","remainingFraction":0.5,"disabled":true}]}]});
        let Some(UsageState::Available { windows, .. }) = parse_summary(&v, SystemTime::now()) else {
            panic!("expected usage")
        };
        assert_eq!(windows.len(), 2);
        assert_eq!((windows[0].label, windows[0].percentage), ("Week", 25.0));
        assert!((windows[1].percentage - 90.0).abs() < 1e-9);
    }

    #[test]
    fn status_models_most_used_first() {
        let v = json!({"userStatus":{"userTier":{"name":"Pro"},"cascadeModelConfigData":{"clientModelConfigs":[
            {"label":"Gemini 3 Pro","quotaInfo":{"remainingFraction":0.9}},
            {"label":"Claude Sonnet","quotaInfo":{"remainingFraction":0.2}},
            {"label":"No quota"}]}}});
        let UsageState::Available { windows, plan, .. } = parse_status(&v, SystemTime::now()) else {
            panic!("expected usage")
        };
        assert_eq!(plan.as_deref(), Some("Pro"));
        assert_eq!(windows.len(), 2);
        assert!((windows[0].percentage - 80.0).abs() < 1e-9);
        assert!(matches!(
            parse_status(&json!({}), SystemTime::now()),
            UsageState::Unavailable(_)
        ));
    }
}
