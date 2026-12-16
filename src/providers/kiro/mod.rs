//! Kiro CLI provider: session detection plus credit usage from `kiro-cli /usage`.
//!
//! The CLI's stored credentials and configuration are never read or modified. We
//! only run the CLI's own `/usage` command. Kiro does not document it for
//! non-interactive use, so failures are reported as Unavailable.

pub mod usage;

use std::time::{Duration, Instant, SystemTime};

use super::cli::{CliJob, JobResult, locate};
use super::{Descriptor, Provider, UsageContext};
use crate::core::state::{ProviderId, UsageState};
use crate::monitor::process::MatchRules;

pub static DESCRIPTOR: Descriptor = Descriptor {
    id: ProviderId::Kiro,
    display_name: "Kiro",
    rules: MatchRules {
        names: &["kiro-cli", "kiro-cli-chat"],
        exe_contains: &[],
        script_contains: &[],
        // The Kiro IDE is a separate product from the CLI.
        exclude_exe_contains: &["kiro.app/", "/programs/kiro/"],
    },
};

const QUERY_TIMEOUT: Duration = Duration::from_secs(25);
/// When no Kiro session is running, usage changes rarely, so query less often.
const IDLE_INTERVAL: Duration = Duration::from_secs(30 * 60);

pub struct KiroProvider {
    job: Option<CliJob>,
    next_due: Instant,
    force: bool,
    last: Option<UsageState>,
}

impl KiroProvider {
    pub fn new() -> KiroProvider {
        KiroProvider {
            job: None,
            next_due: Instant::now(),
            force: true,
            last: None,
        }
    }

    fn finish(&mut self, result: JobResult, now: SystemTime) -> UsageState {
        match result {
            JobResult::Finished {
                stdout,
                stderr,
                success,
            } => match usage::parse(&stdout) {
                Ok(u) => {
                    let mut windows = vec![u.monthly];
                    windows.extend(u.bonus);
                    UsageState::Available {
                        windows,
                        as_of: now,
                        plan: u.plan,
                        notes: u.notes,
                    }
                }
                Err(e) if success => UsageState::Unavailable(e),
                Err(_) => UsageState::Unavailable(usage::failure_reason(&stdout, &stderr)),
            },
            JobResult::TimedOut => UsageState::Unavailable("kiro-cli /usage timed out".into()),
            JobResult::Failed(e) => UsageState::Unavailable(format!("kiro-cli failed: {e}")),
        }
    }

    fn report(&mut self, state: UsageState) -> Option<UsageState> {
        if self.last.as_ref() == Some(&state) {
            return None;
        }
        self.last = Some(state.clone());
        Some(state)
    }
}

impl Default for KiroProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for KiroProvider {
    fn descriptor(&self) -> &'static Descriptor {
        &DESCRIPTOR
    }

    fn poll_usage(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState> {
        if let Some(job) = self.job.as_mut() {
            let result = job.poll()?;
            self.job = None;
            let state = self.finish(result, ctx.now);
            return self.report(state);
        }
        let now = Instant::now();
        if !self.force && now < self.next_due {
            return None;
        }
        self.force = false;
        let interval = if ctx.running {
            ctx.refresh_interval
        } else {
            ctx.refresh_interval.max(IDLE_INTERVAL)
        };
        self.next_due = now + interval;

        let Some(cli) = locate("kiro-cli", ctx.cli_path) else {
            return self.report(UsageState::Unavailable("kiro-cli not found".into()));
        };
        match CliJob::spawn(&cli, &["chat", "--no-interactive", "/usage"], QUERY_TIMEOUT) {
            Ok(job) => {
                self.job = Some(job);
                None
            }
            Err(e) => self.report(UsageState::Unavailable(format!("Cannot start kiro-cli: {e}"))),
        }
    }

    fn request_refresh(&mut self) {
        self.force = true;
    }

    fn shutdown(&mut self) {
        if let Some(mut job) = self.job.take() {
            job.kill();
        }
    }

    fn is_busy(&self) -> bool {
        self.job.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::process::ProcessInfo;

    #[test]
    fn missing_cli_is_unavailable_and_reported_once() {
        let dir = std::env::temp_dir();
        let ctx = UsageContext {
            now: SystemTime::now(),
            data_dir: &dir,
            refresh_interval: Duration::from_secs(300),
            cli_path: Some("/definitely/not/kiro-cli"),
            running: false,
        };
        let mut p = KiroProvider::new();
        assert_eq!(
            p.poll_usage(&ctx),
            Some(UsageState::Unavailable("kiro-cli not found".into()))
        );
        p.request_refresh();
        assert_eq!(p.poll_usage(&ctx), None);
    }

    #[test]
    fn detection_rules() {
        let info = |name: &str, exe: &str| ProcessInfo {
            pid: 1,
            name: name.into(),
            exe: Some(exe.into()),
            ..Default::default()
        };
        let r = &DESCRIPTOR.rules;
        assert!(r.matches(&info("kiro-cli", "/users/a/.local/bin/kiro-cli"), &[]));
        assert!(r.matches(&info("kiro-cli-chat", "c:/users/a/.local/bin/kiro-cli-chat.exe"), &[]));
        assert!(!r.matches(&info("kiro", "/applications/kiro.app/contents/macos/kiro"), &[]));
    }

    #[cfg(unix)]
    #[test]
    fn runs_cli_and_parses_result() {
        let dir = std::env::temp_dir().join(format!("ai-monitor-kiro-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("kiro-cli");
        std::fs::write(&fake, "#!/bin/sh\nprintf 'KIRO PRO\\nMonthly credits:\\n 65%% (resets on 01/01)\\n(650 of 1000 covered in plan)\\n'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fake_s = fake.to_string_lossy().into_owned();
        let ctx = UsageContext {
            now: SystemTime::now(),
            data_dir: &dir,
            refresh_interval: Duration::from_secs(300),
            cli_path: Some(&fake_s),
            running: true,
        };
        let mut p = KiroProvider::new();
        assert_eq!(p.poll_usage(&ctx), None, "query started");
        let deadline = Instant::now() + Duration::from_secs(5);
        let state = loop {
            if let Some(s) = p.poll_usage(&ctx) {
                break s;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(state.primary().unwrap().percentage, 65.0);
        assert!(matches!(state, UsageState::Available { plan: Some(ref p), .. } if p == "KIRO PRO"));
        std::fs::remove_dir_all(dir).ok();
    }
}
