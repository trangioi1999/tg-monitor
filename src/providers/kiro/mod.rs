//! Kiro CLI provider: session detection plus credit usage from `kiro-cli /usage`.
//!
//! Usage comes from Kiro's account endpoint (with `KIRO_API_KEY` when set, else
//! Kiro's sign-in, see `account`), or else from the CLI's own `/usage` command.
//! Nothing of Kiro's is modified. Kiro does not document it for
//! non-interactive use, so failures are reported as Unavailable.

pub mod account;
pub mod context;
pub mod usage;

use std::time::{Duration, Instant, SystemTime};

use super::cli::{CliJob, JobResult, locate};
use super::{Descriptor, InstallHints, Provider, UsageContext};
use crate::core::state::{ProviderId, SetupAction, UsageState};
use crate::monitor::process::MatchRules;

pub static DESCRIPTOR: Descriptor = Descriptor {
    id: ProviderId::Kiro,
    display_name: "Kiro",
    rules: MatchRules {
        // Kiro CLI, and the Kiro IDE (`Kiro.exe`, `Kiro.app/Contents/MacOS/Kiro`). The IDE's
        // helper processes are its children, so each open IDE counts once.
        names: &["kiro-cli", "kiro-cli-chat", "kiro"],
        exe_contains: &[],
        script_contains: &[],
        exclude_exe_contains: &[],
    },
    install: InstallHints {
        commands: &["kiro-cli"],
        apps: &["Kiro"],
        home_markers: &[".kiro"],
    },
};

/// `kiro-cli chat --no-interactive` first waits for the user's MCP servers to
/// start, up to its `mcp.noInteractiveTimeout` (30 s by default in the Amazon Q
/// CLI it derives from), and only then runs `/usage`. So the limit has to be
/// well above 30 s, or every query of a user with MCP servers times out.
const QUERY_TIMEOUT: Duration = Duration::from_secs(90);
/// After a failed sign-in check, look again soon so the row updates once the user signs in.
/// `kiro-cli whoami` only reads the local sign-in.
const WHOAMI_TIMEOUT: Duration = Duration::from_secs(20);
const SIGN_IN_RETRY: Duration = Duration::from_secs(60);
/// Shown when Kiro is on this machine but the CLI, the only usage source, is not.
pub const CLI_MISSING: &str = "Credits need Kiro CLI.";
/// When no Kiro session is running, usage changes rarely, so query less often.
const IDLE_INTERVAL: Duration = Duration::from_secs(30 * 60);

pub struct KiroProvider {
    job: Option<CliJob>,
    /// `kiro-cli whoami` in flight, run before `/usage` when there is no API key.
    whoami: Option<(CliJob, std::path::PathBuf)>,
    /// Account usage request in flight (see `account`). Used instead of the CLI
    /// whenever Kiro has a sign-in on this machine.
    account_job: Option<crate::providers::http::HttpJob>,
    account_enabled: bool,
    /// The request in flight uses `KIRO_API_KEY` (not Kiro's sign-in).
    key_job: bool,
    /// Why the API key request failed, shown if the CLI cannot do better.
    key_failure: Option<String>,
    next_due: Instant,
    force: bool,
    last: Option<UsageState>,
    setup: Option<SetupAction>,
}

impl KiroProvider {
    pub fn new() -> KiroProvider {
        KiroProvider {
            job: None,
            whoami: None,
            account_job: None,
            account_enabled: true,
            key_job: false,
            key_failure: None,
            next_due: Instant::now(),
            force: true,
            last: None,
            setup: None,
        }
    }

    fn finish(&mut self, result: JobResult, now: SystemTime) -> UsageState {
        match result {
            JobResult::Finished {
                stdout,
                stderr,
                success,
            } => match usage::parse(&stdout).or_else(|e| {
                // The Amazon Q CLI that kiro-cli derives from prints slash
                // command output on stderr, so look there too.
                usage::parse(&stderr).map_err(|_| e)
            }) {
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
                Err(_) if success && stdout.trim().is_empty() => {
                    UsageState::Unavailable(usage::no_output_reason(&stderr))
                }
                Err(e) if success => UsageState::Unavailable(e),
                Err(_) => UsageState::Unavailable(usage::failure_reason(&stdout, &stderr)),
            },
            JobResult::TimedOut => UsageState::Unavailable(format!(
                "kiro-cli /usage gave no answer in {} s (it first waits for your MCP servers)",
                QUERY_TIMEOUT.as_secs()
            )),
            JobResult::Failed(e) => UsageState::Unavailable(format!("kiro-cli failed: {e}")),
        }
    }

    /// Runs `kiro-cli chat --no-interactive /usage`, passing on `KIRO_API_KEY` when
    /// it is set only in the user's saved environment.
    fn start_cli(&mut self, ctx: &UsageContext<'_>) -> Option<UsageState> {
        let Some(cli) = locate("kiro-cli", ctx.cli_path) else {
            if let Some(why) = self.key_failure.take() {
                return self.report(UsageState::Unavailable(why));
            }
            self.setup = Some(SetupAction::InstallKiroCli);
            return self.report(UsageState::Unavailable(CLI_MISSING.into()));
        };
        let key = if self.key_failure.is_some() && std::env::var_os(account::KEY_VAR).is_none() {
            account::api_key()
        } else {
            None
        };
        if key.is_none() && std::env::var_os(account::KEY_VAR).is_none() {
            // Without a key, `kiro-cli chat` opens Kiro's sign-in page in the
            // browser when the CLI is signed out. Ask `whoami` first, which only reports.
            return match CliJob::spawn(&cli, &["whoami"], WHOAMI_TIMEOUT) {
                Ok(job) => {
                    self.whoami = Some((job, cli));
                    None
                }
                Err(e) => self.report(UsageState::Unavailable(format!("Cannot start kiro-cli: {e}"))),
            };
        }
        self.start_chat(&cli, key.as_deref())
    }

    fn start_chat(&mut self, cli: &std::path::Path, key: Option<&str>) -> Option<UsageState> {
        let env: Vec<(&str, &str)> = key.map(|k| (account::KEY_VAR, k)).into_iter().collect();
        match CliJob::spawn_with(cli, &["chat", "--no-interactive", "/usage"], &env, QUERY_TIMEOUT) {
            Ok(job) => {
                self.job = Some(job);
                None
            }
            Err(e) => self.report(UsageState::Unavailable(format!("Cannot start kiro-cli: {e}"))),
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
        if let Some(job) = self.account_job.as_mut() {
            let resp = job.poll()?;
            self.account_job = None;
            self.setup = None;
            if !self.key_job {
                return self.report(account::finish(resp, ctx.now));
            }
            let state = account::finish_with_key(resp, ctx.now);
            if let UsageState::Unavailable(why) = &state {
                // Kiro CLI reads the same key: let it try `/usage` before giving up.
                self.key_failure = Some(why.clone());
                return self.start_cli(ctx);
            }
            return self.report(state);
        }
        if let Some((job, _)) = self.whoami.as_mut() {
            let result = job.poll()?;
            let (_, cli) = self.whoami.take()?;
            if usage::signed_in(&result) {
                return self.start_chat(&cli, None);
            }
            self.key_failure = None;
            self.setup = Some(SetupAction::SignInKiro);
            self.next_due = Instant::now() + SIGN_IN_RETRY;
            let state = match result {
                JobResult::Finished { .. } => UsageState::Unavailable(usage::NOT_SIGNED_IN_KEY.into()),
                other => self.finish(other, ctx.now),
            };
            return self.report(state);
        }
        if let Some(job) = self.job.as_mut() {
            let result = job.poll()?;
            self.job = None;
            let mut state = self.finish(result, ctx.now);
            self.setup = None;
            if let (UsageState::Unavailable(cli), Some(key)) = (&state, self.key_failure.take()) {
                state = UsageState::Unavailable(format!("{key} {cli}"));
            }
            if state == UsageState::Unavailable(usage::NOT_SIGNED_IN.into()) {
                self.setup = Some(SetupAction::SignInKiro);
                self.next_due = Instant::now() + SIGN_IN_RETRY;
            }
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

        self.key_failure = None;
        self.key_job = false;
        // An API key is what the user chose for Kiro CLI: use it first.
        if self.account_enabled
            && let Some(key) = account::api_key()
        {
            self.key_job = true;
            self.account_job = Some(account::start_with_key(&key));
            return None;
        }
        // Account usage covers the IDE, extensions and the CLI alike, and needs
        // no CLI run: use it whenever Kiro is signed in on this machine.
        if self.account_enabled && account::has_sign_in() {
            match account::start(ctx.now) {
                Ok(job) => {
                    self.account_job = Some(job);
                    return None;
                }
                Err(state) => {
                    self.setup = None;
                    return self.report(state);
                }
            }
        }

        self.start_cli(ctx)
    }

    fn request_refresh(&mut self) {
        self.force = true;
    }

    fn shutdown(&mut self) {
        if let Some(mut job) = self.job.take() {
            job.kill();
        }
        if let Some((mut job, _)) = self.whoami.take() {
            job.kill();
        }
    }

    fn is_busy(&self) -> bool {
        self.job.is_some() || self.whoami.is_some() || self.account_job.is_some()
    }

    fn setup(&self) -> Option<SetupAction> {
        self.setup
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
        p.account_enabled = false;
        assert_eq!(p.poll_usage(&ctx), Some(UsageState::Unavailable(CLI_MISSING.into())));
        assert_eq!(p.setup(), Some(SetupAction::InstallKiroCli));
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
        assert!(r.matches(&info("kiro", "/applications/kiro.app/contents/macos/kiro"), &[]));
        assert!(r.matches(&info("kiro", "c:/users/a/appdata/local/programs/kiro/kiro.exe"), &[]));
        assert!(!r.matches(
            &info("kiro helper (renderer)", "/applications/kiro.app/contents/frameworks/x"),
            &[]
        ));
    }

    #[cfg(unix)]
    #[test]
    fn runs_cli_and_parses_result() {
        let dir = std::env::temp_dir().join(format!("tg-monitor-kiro-{}", std::process::id()));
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
        p.account_enabled = false;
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
