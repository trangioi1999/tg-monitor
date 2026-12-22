//! The monitor worker: one background thread that scans processes, polls usage
//! sources, and publishes a snapshot when something changed.
//!
//! The thread sleeps on a bounded command channel between ticks, so it costs
//! nothing between them, and shutdown is immediate.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use super::config::Settings;
use super::state::{Activity, ProviderId, ProviderStatus, Session, SharedSnapshot, Snapshot, StopState, UsageState};
use crate::monitor::process::ProcessTable;
use crate::monitor::scanner::{ProcessScanner, StopRequest, stop_session};
use crate::providers::{Provider, UsageContext, registry};
use crate::storage::history::History;

pub enum WorkerCommand {
    RefreshNow,
    /// Stop the session whose process is this PID. Anything else is ignored.
    StopSession(u32),
    UpdateSettings(Box<Settings>),
    Shutdown,
}

/// Receives snapshots on the worker thread and forwards them to the UI.
pub trait SnapshotSink: Send + 'static {
    /// Returns false when the UI is gone and the worker should stop.
    fn publish(&self, snapshot: SharedSnapshot) -> bool;
}

pub struct Worker {
    tx: SyncSender<WorkerCommand>,
    handle: Option<JoinHandle<()>>,
}

/// How often to poll a provider that has work in flight (a CLI query).
const BUSY_POLL: Duration = Duration::from_millis(250);

impl Worker {
    pub fn spawn<S: SnapshotSink>(settings: Settings, data_dir: PathBuf, sink: S) -> Worker {
        let (tx, rx) = sync_channel(8);
        let handle = std::thread::Builder::new()
            .name("monitor".into())
            .stack_size(512 * 1024)
            .spawn(move || run(settings, data_dir, sink, rx))
            .expect("spawn monitor thread");
        Worker {
            tx,
            handle: Some(handle),
        }
    }

    pub fn send(&self, cmd: WorkerCommand) {
        // A full queue means a refresh is already pending. Dropping the command is fine.
        let _ = self.tx.try_send(cmd);
    }

    pub fn shutdown(&mut self) {
        let _ = self.tx.send(WorkerCommand::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn initial_statuses(_settings: &Settings) -> Vec<ProviderStatus> {
    registry()
        .iter()
        .map(|p| p.descriptor())
        .map(|d| ProviderStatus {
            id: d.id,
            display_name: d.display_name,
            activity: Activity::default(),
            sessions: Vec::new(),
            usage: UsageState::NotChecked,
            installed: false,
            setup: None,
            last_updated: None,
        })
        .collect()
}

struct Monitor {
    settings: Settings,
    data_dir: PathBuf,
    scanner: Option<ProcessScanner>,
    providers: Vec<Box<dyn Provider>>,
    statuses: Vec<ProviderStatus>,
    history: History,
    metrics: super::state::SelfMetrics,
    machine: super::state::MachineMetrics,
    next_scan: Instant,
    next_install_check: Instant,
    /// Sessions the user asked to stop, by PID.
    stops: std::collections::HashMap<u32, PendingStop>,
    /// Tails of running Claude sessions' transcripts: what each is doing.
    transcripts: crate::providers::claude::transcript::Transcripts,
    /// Kiro CLI's session files: how full each running session's context is.
    kiro_sessions: crate::providers::kiro::context::Sessions,
}

#[derive(Debug, Clone)]
struct PendingStop {
    start_time: u64,
    asked: Instant,
    /// Unix: SIGKILL was sent after SIGTERM was not enough.
    forced: bool,
    failed: Option<(String, Instant)>,
}

/// How often to look for newly installed or removed tools.
const INSTALL_CHECK: Duration = Duration::from_secs(60);
/// How often to scan while a session is stopping.
const STOP_POLL: Duration = Duration::from_millis(400);
/// Unix: how long a session gets to exit after SIGTERM before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(3);
/// After this, a session that is still running is reported as not stopped.
const STOP_GIVE_UP: Duration = Duration::from_secs(10);
/// How long a "could not stop" message stays on the row.
const STOP_FAILED_SHOWN: Duration = Duration::from_secs(20);

const STOP_DENIED: &str = "No permission. Close it in its own window.";
const STOP_TIMED_OUT: &str = "It did not exit. Close it in its own window.";

impl Monitor {
    fn new(settings: Settings, data_dir: PathBuf) -> Monitor {
        let history = if settings.record_history {
            History::open(&data_dir.join("history.db"))
        } else {
            History::disabled()
        };
        let providers = registry();
        let statuses = providers
            .iter()
            .map(|p| ProviderStatus {
                id: p.descriptor().id,
                display_name: p.descriptor().display_name,
                activity: Activity::default(),
                sessions: Vec::new(),
                usage: UsageState::NotChecked,
                installed: false,
                setup: None,
                last_updated: None,
            })
            .collect();
        Monitor {
            settings,
            data_dir,
            scanner: ProcessScanner::new(),
            providers,
            statuses,
            history,
            metrics: Default::default(),
            machine: Default::default(),
            next_scan: Instant::now(),
            next_install_check: Instant::now(),
            stops: Default::default(),
            transcripts: crate::providers::claude::transcript::Transcripts::new(),
            kiro_sessions: Default::default(),
        }
    }

    /// A few `stat` calls per provider: CLI on PATH, app bundle, or its home folder.
    fn check_installed(&mut self) {
        for (provider, status) in self.providers.iter().zip(self.statuses.iter_mut()) {
            let cli_path = self.settings.provider(status.id).cli_path.as_deref();
            status.installed = crate::providers::is_installed(provider.descriptor(), cli_path);
        }
    }

    fn scan(&mut self) {
        let Some(scanner) = self.scanner.as_mut() else { return };
        let table = scanner.scan();
        let me = scanner.self_pid();
        let roots: Vec<Vec<u32>> = self
            .providers
            .iter()
            .map(|provider| {
                let d = provider.descriptor();
                let extra = &self.settings.provider(d.id).extra_process_names;
                table.session_roots(|p| d.rules.matches(p, extra), Some(me))
            })
            .collect();
        let keys: Vec<(u32, u64)> = roots
            .iter()
            .flatten()
            .filter_map(|pid| table.get(*pid).map(|p| (p.pid, p.start_time)))
            .collect();
        let dirs = scanner.working_dirs(&keys);
        self.metrics = scanner.self_metrics();
        self.machine = scanner.machine_metrics();
        self.update_stops(&table);
        let wants_context = self
            .statuses
            .iter()
            .zip(&roots)
            .any(|(s, r)| s.id == ProviderId::Claude && !r.is_empty());
        let contexts = if wants_context {
            crate::providers::claude::statusline::load_contexts(&self.data_dir, now_unix())
        } else {
            Vec::new()
        };
        let scan_at = Instant::now();
        for (status, roots) in self.statuses.iter_mut().zip(roots) {
            let is_claude = status.id == ProviderId::Claude;
            // A folder identifies a transcript only when one session works in it.
            let shared_cwd = |cwd: &std::path::Path| {
                roots
                    .iter()
                    .filter(|pid| dirs.get(pid).is_some_and(|d| d == cwd))
                    .count()
                    > 1
            };
            let transcripts = &mut self.transcripts;
            let mut sessions: Vec<Session> = roots
                .iter()
                .filter_map(|pid| table.get(*pid))
                .map(|p| {
                    let rec = if is_claude {
                        context_of(&contexts, p.pid, p.start_time)
                    } else {
                        None
                    };
                    Session {
                        pid: p.pid,
                        start_time: p.start_time,
                        cwd: dirs.get(&p.pid).cloned(),
                        host: table.host_of(p.pid),
                        stop: stop_state(&self.stops, p.pid),
                        name: rec.and_then(|r| r.name.clone()),
                        context: rec.and_then(|r| r.usage()),
                        activity: if is_claude {
                            let cwd = dirs.get(&p.pid).filter(|d| !shared_cwd(d));
                            transcripts.activity(
                                rec.map(|r| r.session_id.as_str()),
                                cwd.map(|d| d.as_path()),
                                p.start_time,
                                scan_at,
                            )
                        } else {
                            None
                        },
                    }
                })
                .collect();
            if status.id == ProviderId::Kiro && !self.settings.kiro.disabled {
                // Only the CLI's own sessions: the IDE counts as a session too.
                let is_cli = |s: &Session| {
                    table
                        .get(s.pid)
                        .is_some_and(|p| p.name.to_ascii_lowercase().starts_with("kiro-cli"))
                };
                let mut cli: Vec<&mut Session> = sessions.iter_mut().filter(|s| is_cli(s)).collect();
                let keys: Vec<_> = cli.iter().map(|s| (s.cwd.clone(), s.start_time)).collect();
                for (s, rec) in cli.iter_mut().zip(self.kiro_sessions.records(&keys)) {
                    if let Some(rec) = rec {
                        s.name = rec.name;
                        s.context = rec.context;
                    }
                }
            }
            sessions.sort_by_key(|s| (s.start_time, s.pid));
            status.activity.active_sessions = sessions.len() as u32;
            status.sessions = sessions;
        }
        self.transcripts.finish_scan();
    }

    /// Drops stops whose process has exited, escalates (Unix) or gives up on
    /// those that take too long, and forgets old failures.
    fn update_stops(&mut self, table: &ProcessTable) {
        let now = Instant::now();
        self.stops.retain(|pid, stop| {
            let alive = table.get(*pid).is_some_and(|p| p.start_time == stop.start_time);
            match &stop.failed {
                _ if !alive => false,
                Some((_, at)) => now.duration_since(*at) < STOP_FAILED_SHOWN,
                None => true,
            }
        });
        for (pid, stop) in self.stops.iter_mut().filter(|(_, s)| s.failed.is_none()) {
            let waited = now.duration_since(stop.asked);
            if cfg!(unix) && !stop.forced && waited >= STOP_GRACE {
                stop.forced = true;
                if stop_session(*pid, stop.start_time, &table.descendants(*pid), true) == StopRequest::Denied {
                    stop.failed = Some((STOP_DENIED.into(), now));
                }
            } else if waited >= STOP_GIVE_UP {
                stop.failed = Some((STOP_TIMED_OUT.into(), now));
            }
        }
    }

    /// Stops a session the user chose. Only a PID that is a session right now is
    /// accepted, so this can never end an unrelated process.
    fn request_stop(&mut self, pid: u32) {
        let Some(session) = self.statuses.iter().flat_map(|s| &s.sessions).find(|s| s.pid == pid) else {
            return;
        };
        if self.stops.get(&pid).is_some_and(|s| s.failed.is_none()) {
            return;
        }
        let start_time = session.start_time;
        tracing::info!("stopping session {pid}");
        let failed = match stop_session(pid, start_time, &[], false) {
            StopRequest::Sent | StopRequest::Gone => None,
            StopRequest::Denied => Some((STOP_DENIED.to_owned(), Instant::now())),
        };
        self.stops.insert(
            pid,
            PendingStop {
                start_time,
                asked: Instant::now(),
                forced: false,
                failed,
            },
        );
        let state = stop_state(&self.stops, pid);
        for s in self.statuses.iter_mut().flat_map(|s| s.sessions.iter_mut()) {
            if s.pid == pid {
                s.stop = state.clone();
            }
        }
        self.next_scan = Instant::now() + STOP_POLL;
    }

    fn stopping(&self) -> bool {
        self.stops.values().any(|s| s.failed.is_none())
    }

    fn poll_usage(&mut self) {
        let now = SystemTime::now();
        for (provider, status) in self.providers.iter_mut().zip(self.statuses.iter_mut()) {
            let ps = self.settings.provider(status.id);
            if ps.disabled {
                continue;
            }
            let ctx = UsageContext {
                now,
                data_dir: &self.data_dir,
                refresh_interval: Duration::from_secs(self.settings.usage_refresh_secs),
                cli_path: ps.cli_path.as_deref(),
                running: status.activity.is_running(),
            };
            if let Some(state) = provider.poll_usage(&ctx) {
                if let UsageState::Available { windows, as_of, .. } = &state
                    && status.usage.windows() != windows.as_slice()
                {
                    self.history.record(status.id, *as_of, windows);
                }
                status.usage = state;
                status.last_updated = Some(now);
            }
            status.setup = provider.setup();
        }
    }

    fn snapshot(&self, scan_duration: Duration) -> Snapshot {
        Snapshot {
            // Hidden providers are published too: the Settings window lists them.
            // The widget's view model leaves them out.
            providers: self.statuses.clone(),
            metrics: self.metrics,
            machine: self.machine,
            taken_at: SystemTime::now(),
            scan_duration,
        }
    }

    /// Whether a polled provider has work in flight. A hidden provider is not
    /// polled, so its work would never finish here and must not keep the worker awake.
    fn busy(&self) -> bool {
        self.providers
            .iter()
            .any(|p| !self.settings.provider(p.descriptor().id).disabled && p.is_busy())
    }
}

fn stop_state(stops: &std::collections::HashMap<u32, PendingStop>, pid: u32) -> StopState {
    match stops.get(&pid) {
        None => StopState::Running,
        Some(PendingStop {
            failed: Some((why, _)), ..
        }) => StopState::Failed(why.clone()),
        Some(_) => StopState::Stopping,
    }
}

fn minute_of(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() / 60)
        .unwrap_or(0)
}

fn run<S: SnapshotSink>(settings: Settings, data_dir: PathBuf, sink: S, rx: Receiver<WorkerCommand>) {
    let mut m = Monitor::new(settings, data_dir);
    let mut last: Option<Snapshot> = None;
    loop {
        let now = Instant::now();
        if now >= m.next_install_check {
            m.check_installed();
            m.next_install_check = now + INSTALL_CHECK;
        }
        if now >= m.next_scan {
            m.scan();
            m.next_scan = now + Duration::from_secs(m.settings.process_scan_secs);
        }
        if !m.stops.is_empty() {
            // Follow a stop closely, and clear a failure message when it expires.
            let poll = if m.stopping() {
                STOP_POLL
            } else {
                Duration::from_secs(1)
            };
            m.next_scan = m.next_scan.min(now + poll);
        }
        m.poll_usage();

        let scan_duration = m.scanner.as_ref().map(|s| s.last_scan).unwrap_or_default();
        let snap = m.snapshot(scan_duration);
        // Publish on content change, and once a minute so reset countdowns stay current.
        let changed = last.as_ref().is_none_or(|l| {
            l.providers != snap.providers
                || l.metrics != snap.metrics
                || l.machine != snap.machine
                || minute_of(l.taken_at) != minute_of(snap.taken_at)
        });
        if changed {
            if !sink.publish(Arc::new(snap.clone())) {
                break;
            }
            last = Some(snap);
        }

        let mut wait = m.next_scan.saturating_duration_since(Instant::now());
        if m.busy() {
            wait = wait.min(BUSY_POLL);
        }
        match rx.recv_timeout(wait) {
            Ok(WorkerCommand::RefreshNow) => {
                m.providers.iter_mut().for_each(|p| p.request_refresh());
                m.next_scan = Instant::now();
                m.next_install_check = Instant::now();
            }
            Ok(WorkerCommand::StopSession(pid)) => m.request_stop(pid),
            Ok(WorkerCommand::UpdateSettings(s)) => {
                if s.record_history && !m.history.is_enabled() {
                    m.history = History::open(&m.data_dir.join("history.db"));
                } else if !s.record_history {
                    m.history = History::disabled();
                }
                m.settings = *s;
                m.next_scan = Instant::now();
            }
            Ok(WorkerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    m.providers.iter_mut().for_each(|p| p.shutdown());
}

fn now_unix() -> i64 {
    crate::providers::claude::statusline::now_secs()
}

/// The newest record written from inside this session. The process must have
/// started before the record, so a reused PID never matches.
fn context_of(
    records: &[crate::providers::claude::statusline::ContextRecord],
    pid: u32,
    start_time: u64,
) -> Option<&crate::providers::claude::statusline::ContextRecord> {
    records
        .iter()
        .filter(|r| r.pids.contains(&pid) && r.updated_at + 5 >= start_time as i64)
        .max_by_key(|r| r.updated_at)
}

/// One process scan, as JSON: sessions per provider (each with the terminal or
/// editor it runs in) and the matched processes
/// (pid, parent, name, executable path, script path). Used by `tg-monitor --scan`
/// to check detection rules on a machine. Command-line arguments are not included.
pub fn scan_report(settings: &Settings) -> serde_json::Value {
    let Some(mut scanner) = ProcessScanner::new() else {
        return serde_json::json!({ "error": "process scanning is not supported here" });
    };
    let table = scanner.scan();
    let me = scanner.self_pid();
    let mut out = serde_json::Map::new();
    for provider in registry() {
        let d = provider.descriptor();
        let extra = &settings.provider(d.id).extra_process_names;
        let matched: Vec<serde_json::Value> = table
            .processes
            .iter()
            .filter(|p| d.rules.matches(p, extra))
            .map(|p| serde_json::json!({ "pid": p.pid, "parent": p.parent, "name": p.name, "exe": p.exe, "script": p.script }))
            .collect();
        let roots = table.session_roots(|p| d.rules.matches(p, extra), Some(me));
        let sessions: Vec<serde_json::Value> = roots
            .iter()
            .map(|pid| serde_json::json!({ "pid": pid, "host": table.host_of(*pid) }))
            .collect();
        out.insert(
            d.id.key().to_owned(),
            serde_json::json!({
                "sessions": roots.len(),
                "session_processes": sessions,
                "matched_processes": matched,
            }),
        );
    }
    serde_json::Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn context_goes_to_the_session_above_the_bridge() {
        use crate::providers::claude::statusline::ContextRecord;
        let rec = |pids: Vec<u32>, at, pct: f64| ContextRecord {
            format: 1,
            updated_at: at,
            name: None,
            model: None,
            used_percentage: pct,
            used_tokens: 1,
            window_tokens: 2,
            pids,
            session_id: String::new(),
        };
        let records = [
            rec(vec![900, 100, 1], 2_000, 10.0),
            rec(vec![901, 100, 1], 2_500, 20.0),
            rec(vec![902, 200, 1], 1_000, 30.0),
        ];
        // The newest record written below session 100.
        assert_eq!(context_of(&records, 100, 1_500).unwrap().used_percentage, 20.0);
        // PID 200 now belongs to a process that started after the record: not its data.
        assert!(context_of(&records, 200, 5_000).is_none());
        assert!(context_of(&records, 300, 0).is_none());
    }

    struct Collect(Arc<Mutex<Vec<SharedSnapshot>>>);
    impl SnapshotSink for Collect {
        fn publish(&self, s: SharedSnapshot) -> bool {
            self.0.lock().unwrap().push(s);
            true
        }
    }

    #[test]
    fn a_hidden_provider_does_not_keep_the_worker_awake() {
        struct Busy;
        impl Provider for Busy {
            fn descriptor(&self) -> &'static crate::providers::Descriptor {
                &crate::providers::claude::DESCRIPTOR
            }
            fn poll_usage(&mut self, _: &UsageContext<'_>) -> Option<UsageState> {
                None
            }
            fn is_busy(&self) -> bool {
                true
            }
        }
        let settings = Settings {
            record_history: false,
            ..Settings::default()
        };
        let mut m = Monitor::new(settings, std::env::temp_dir());
        m.providers = vec![Box::new(Busy)];
        assert!(m.busy());
        // Hidden while its request is in flight.
        m.settings.provider_mut(ProviderId::Claude).disabled = true;
        assert!(!m.busy());
    }

    #[test]
    fn worker_publishes_and_shuts_down_promptly() {
        let dir = std::env::temp_dir().join(format!("tg-monitor-worker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let settings = Settings {
            record_history: false,
            kiro: crate::core::config::ProviderSettings {
                cli_path: Some("/nonexistent/kiro-cli".into()),
                ..Default::default()
            },
            gemini: crate::core::config::ProviderSettings {
                disabled: true,
                ..Default::default()
            },
            ..Settings::default()
        };
        let mut w = Worker::spawn(settings, dir.clone(), Collect(got.clone()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while got.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "no snapshot published");
            std::thread::sleep(Duration::from_millis(20));
        }
        let start = Instant::now();
        w.shutdown();
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "shutdown must not wait for the next tick"
        );

        let snap = got.lock().unwrap().last().unwrap().clone();
        let gemini = snap.provider(crate::core::state::ProviderId::Gemini).unwrap();
        assert_eq!(
            gemini.usage,
            UsageState::NotChecked,
            "a hidden provider is listed for Settings but not polled"
        );
        let claude = snap.provider(crate::core::state::ProviderId::Claude).unwrap();
        assert!(
            matches!(claude.usage, UsageState::Unavailable(_)),
            "no bridge file means Unavailable, never a number"
        );
        assert!(snap.metrics.memory_bytes > 0);
        std::fs::remove_dir_all(dir).ok();
    }
}
